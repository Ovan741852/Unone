import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.module.js';
import * as PLAYER_THREE from '../vendor/three/three.player.min.js';
import {createParticleRenderer,flatLayer,flatLayers} from './particles.js';

test('particle renderer batches instances by authored shape and blend, and releases pooled resources',()=>{
  const meshes=new Set(),scene={add(mesh){meshes.add(mesh);},remove(mesh){meshes.delete(mesh);}};
  const renderer=createParticleRenderer(THREE,scene);
  const particles=[
    {position:{x:0,y:0,z:0},size:1,color:[1,.2,.1,1],rotation:.2,sprite_shape:'diamond',additive:true},
    {position:{x:1,y:0,z:0},size:.5,color:[.2,.8,1,1],rotation:0,sprite_shape:'diamond',additive:true},
    {position:{x:0,y:1,z:0},size:.5,color:[.4,1,.2,1],rotation:0,sprite_shape:'ring',additive:false},
  ];
  renderer.draw(particles,new THREE.PerspectiveCamera());
  assert.equal(renderer.count,3);
  assert.equal(renderer.drawCalls,3);
  assert.equal(meshes.size,3);
  assert.ok([...meshes].every(mesh=>mesh.isInstancedMesh));
  assert.deepEqual(renderer.debugBatches.map(b=>b.key),['diamond|1|7|7|1|1','diamond|1|7|1|6|7','ring|0|7|3|7|1']);
  renderer.draw([]);
  assert.equal(renderer.count,0);
  assert.equal(renderer.drawCalls,0);
  renderer.dispose();
  assert.equal(meshes.size,0);
});

test('particle pool releases instance buffers on growth, idle eviction and idempotent teardown',()=>{
 let built=0,disposed=0,colors=0;const live=new Set();
 class Mesh extends THREE.InstancedMesh{
  constructor(...args){super(...args);built++;this.addEventListener('dispose',()=>disposed++);}
 }
 class Color extends THREE.Color{constructor(...args){super(...args);colors++;}}
 const scene={add:m=>live.add(m),remove:m=>live.delete(m)};
 const renderer=createParticleRenderer({...THREE,InstancedMesh:Mesh,Color},scene);
 const p={position:{x:0,y:0,z:0},size:1,color:[1,1,1,1],sprite_shape:'diamond',additive:true};
 renderer.draw([p]);assert.equal(built,1);
 const firstColors=colors;for(let i=0;i<120;i++)renderer.draw([p]);
 assert.equal(built,1);assert.equal(colors,firstColors,'steady-state draws reuse material tint');
 renderer.draw([p,p,p]);assert.equal(built,2);assert.equal(disposed,1,'grown mesh instanceMatrix is released');
 renderer.draw([]);assert.equal(live.size,1,'short gaps reuse the pool');
 for(let i=1;i<120;i++)renderer.draw([]);
 assert.equal(live.size,0);assert.equal(disposed,2,'inactive historical bins cannot retain GPU buffers indefinitely');
 renderer.draw([p]);assert.equal(built,3);renderer.dispose();renderer.dispose();
 assert.equal(disposed,built);assert.equal(live.size,0);
});

test('active historical peaks obey the aggregate capacity budget and stable small bins do not churn',()=>{
 let built=0,disposed=0;const meshes=new Set();
 class Mesh extends THREE.InstancedMesh{constructor(...args){super(...args);built++;this.addEventListener('dispose',()=>disposed++);}}
 const renderer=createParticleRenderer({...THREE,InstancedMesh:Mesh},{add:m=>meshes.add(m),remove:m=>meshes.delete(m)});
 const colors=Array.from({length:32},(_,i)=>({position:{x:i,y:0,z:0},size:1,color:[(i%8)/7,Math.floor(i/8)/7,1,1],sprite_shape:'diamond',additive:true}));
 for(let peak=0;peak<colors.length;peak++){
  const samples=[...colors,...Array(4095).fill(colors[peak])];renderer.draw(samples);
  const metrics=renderer.metrics();assert.equal(renderer.count,samples.length);
  assert(metrics.capacity<=Math.max(4096,samples.length*4),'historical active peaks cannot accumulate one full buffer per color');
  assert.equal([...meshes].reduce((n,m)=>n+m.count,0),samples.length);
 }
 renderer.draw(colors);assert(renderer.metrics().capacity<=4096);
 const steady={built,disposed,compactions:renderer.metrics().compactions};
 for(let i=0;i<120;i++)renderer.draw(colors);
 assert.deepEqual({built,disposed,compactions:renderer.metrics().compactions},steady,'fixed live bins perform no repeated rebuild or compaction');
 renderer.dispose();assert.equal(disposed,built);assert.equal(renderer.metrics().capacity,0);assert.equal(meshes.size,0);
});
test('image particles borrow the sprite texture, keep its aspect and draw sprite_shape until it is ready',()=>{
  const meshes=new Set(),scene={add(m){meshes.add(m);},remove(m){meshes.delete(m);}};
  const heart=new THREE.Texture({width:64,height:32});let ready=false,asked=0,heartDisposed=false;heart.addEventListener('dispose',()=>{heartDisposed=true;});
  const renderer=createParticleRenderer(THREE,scene,{imageTexture:id=>{asked++;return id==='asset://fx/heart'&&ready?heart:null;}});
  const p=x=>({position:{x,y:0,z:0},size:2,color:[1,1,1,1],sprite_shape:'diamond',texture:'asset://fx/heart',additive:false});
  renderer.draw([p(0),p(1)]);
  assert.deepEqual(renderer.debugBatches.filter(b=>b.count>0).map(b=>b.key),['diamond|0|7|7|7|7'],'the silhouette stands in until the image is ready');
  assert.equal(asked,1,'one lookup per image per frame');
  ready=true;renderer.draw([p(0),p(1),{position:{x:0,y:0,z:0},size:1,color:[1,1,1,1],sprite_shape:'ring',additive:true}]);
  assert.deepEqual(renderer.debugBatches.filter(b=>b.count>0).map(b=>b.key).sort(),['image:asset://fx/heart|0|7|7|7|7','ring|1|7|7|7|7']);
  const imageMesh=[...meshes].find(m=>m.material.map===heart);
  assert.ok(imageMesh,'the image is the material map');assert.equal(imageMesh.count,2);
  const m=imageMesh.instanceMatrix.array;
  assert.ok(Math.abs(Math.hypot(m[0],m[1],m[2])-4)<1e-6,'the width follows the 2:1 image');
  assert.ok(Math.abs(Math.hypot(m[4],m[5],m[6])-2)<1e-6,'size is the image height');
  renderer.dispose();
  assert.equal(heartDisposed,false,'a borrowed texture stays owned by the sprite cache');assert.equal(meshes.size,0);
});

test('blending and eroding particles share one draw per image with per-instance cells and effects',()=>{
  const meshes=new Set(),scene={add(m){meshes.add(m);},remove(m){meshes.delete(m);}};
  const sheet=new THREE.Texture({width:128,height:64});sheet.flipY=true;
  const renderer=createParticleRenderer(THREE,scene,{imageTexture:()=>sheet});
  const p=(x,uv,uv_next,frame_blend,erosion)=>({position:{x,y:0,z:0},size:3,color:[1,1,1,1],sprite_shape:'soft_circle',texture:'asset://fx/sheet',uv,uv_next,frame_blend,erosion,additive:false});
  renderer.draw([p(0,[0,0,.5,.5],[.5,0,.5,.5],.25,[.3,.2]),p(1,[.5,.5,.5,.5],[.5,.5,.5,.5],0,undefined)]);
  const live=[...meshes].filter(m=>m.count>0);
  assert.equal(live.length,1,'both cells draw from one image group');
  const mesh=live[0];assert.equal(mesh.material.map,sheet,'the whole image is the map');assert.equal(mesh.count,2);
  const batch=renderer.debugBatches.find(b=>b.count>0);
  assert.ok(batch.key.startsWith('fx:image:asset://fx/sheet|0|7'));
  assert.deepEqual(batch.firstCell,[0,.5,.5,.5],'the top-left cell sits in the upper half of a flipped image');
  assert.deepEqual(batch.firstCellNext,[.5,.5,.5,.5]);
  assert.ok(Math.abs(batch.firstFx[0]-.25)<1e-6&&Math.abs(batch.firstFx[1]-.3)<1e-6&&Math.abs(batch.firstFx[2]-.2)<1e-6&&batch.firstFx[3]===1);
  const m=mesh.instanceMatrix.array;assert.ok(Math.abs(Math.hypot(m[0],m[1],m[2])-6)<1e-6,'a 64x32 cell is twice as wide as tall');
  assert.equal(mesh.material.customProgramCacheKey(),'unone-particle-fx-v1');
  const shader={vertexShader:THREE.ShaderLib.basic.vertexShader,fragmentShader:THREE.ShaderLib.basic.fragmentShader};
  mesh.material.onBeforeCompile(shader);
  assert.ok(shader.vertexShader.includes('vCellUv = aCell.xy + uv * aCell.zw;'),'the cell is chosen per instance');
  assert.ok(shader.fragmentShader.includes('mix(texture2D(map, vCellUv), texture2D(map, vCellNextUv), vFx.x)')&&shader.fragmentShader.includes('smoothstep(vFx.y, vFx.y + vFx.z'),'cells cross-fade and alpha erodes');
  const eroding={position:{x:0,y:0,z:0},size:1,color:[1,1,1,1],sprite_shape:'soft_circle',erosion:[.5,.1],additive:true};
  renderer.draw([eroding]);
  assert.deepEqual(renderer.debugBatches.filter(b=>b.count>0).map(b=>b.key),['fx:soft_circle|1|7|7|7|7'],'a dissolving shape takes the effect path too');
  renderer.dispose();assert.equal(meshes.size,0);
});

test('the effect path runs on the trimmed Three bundle the exported player loads',()=>{
  const meshes=new Set(),scene={add(m){meshes.add(m);},remove(m){meshes.delete(m);}};
  const renderer=createParticleRenderer(PLAYER_THREE,scene);
  renderer.draw([{position:{x:0,y:0,z:0},size:1,color:[1,1,1,1],sprite_shape:'soft_circle',erosion:[.4,.2],additive:false}]);
  assert.equal(renderer.count,1);assert.equal([...meshes][0].geometry.attributes.aFx.count,1);
  renderer.dispose();assert.equal(meshes.size,0);
});

test('flipbook cells draw their part of the image with the cell aspect and their clones are released',()=>{
  const meshes=new Set(),scene={add(m){meshes.add(m);},remove(m){meshes.delete(m);}};
  const sheet=new THREE.Texture({width:128,height:64});sheet.flipY=true;sheet.needsUpdate=true;let disposedClones=0,sheetDisposed=false;
  const uploaded=sheet.source.version;
  sheet.addEventListener('dispose',()=>{sheetDisposed=true;});
  const renderer=createParticleRenderer(THREE,scene,{imageTexture:()=>sheet});
  const p=(x,uv)=>({position:{x,y:0,z:0},size:3,color:[1,1,1,1],sprite_shape:'soft_circle',texture:'asset://fx/sheet',uv,additive:false});
  renderer.draw([p(0,[0,0,.5,.5]),p(1,[.5,.5,.5,.5]),p(2,[0,0,.5,.5])]);
  const live=[...meshes].filter(m=>m.count>0);
  assert.equal(live.length,2,'one batch per cell');
  const first=live.find(m=>m.material.map.offset.x===0),last=live.find(m=>m.material.map.offset.x===.5);
  assert.equal(first.count,2);assert.deepEqual([first.material.map.repeat.x,first.material.map.repeat.y],[.5,.5]);
  assert.equal(first.material.map.offset.y,.5,'the top-left cell sits in the upper half of a flipped image');
  assert.equal(last.material.map.offset.y,0);
  assert.equal(first.material.map.source,sheet.source,'cells share the image source');
  assert.equal(sheet.source.version,uploaded,'a new cell does not mark the sheet to be uploaded again');
  const m=first.instanceMatrix.array;assert.ok(Math.abs(Math.hypot(m[0],m[1],m[2])-6)<1e-6,'a 64x32 cell is twice as wide as tall');
  for(const mesh of live)mesh.material.map.addEventListener('dispose',()=>disposedClones++);
  renderer.dispose();assert.equal(disposedClones,2);assert.equal(sheetDisposed,false);
});

test('flipbook cells leave with their image',()=>{
  const scene={add(){},remove(){}},sheet=new THREE.Texture({width:128,height:64});let drawn=0;
  const renderer=createParticleRenderer(THREE,scene,{imageTexture:()=>sheet}),clone=sheet.clone.bind(sheet);let clones=0,disposed=0;
  sheet.clone=()=>{const cell=clone();clones++;cell.addEventListener('dispose',()=>disposed++);return cell;};
  // Another tint is another batch over the same cell.
  const draw=()=>renderer.draw([{position:{x:0,y:0,z:0},size:3,color:[(drawn++%8)/7,1,1,1],sprite_shape:'soft_circle',texture:'asset://fx/sheet',uv:[0,0,.5,.5],additive:false}]);
  draw();draw();assert.deepEqual([clones,disposed],[1,0]);
  sheet.dispose();assert.equal(disposed,1);
  draw();assert.deepEqual([clones,disposed],[2,1]);renderer.dispose();assert.equal(disposed,2);
});

test('without a 3D camera particles are painted after the layers their height reaches',()=>{
 const scene=new THREE.Scene(),sprite=layer=>{const mesh=new THREE.Mesh(new THREE.PlaneGeometry(),new THREE.MeshBasicMaterial({transparent:true}));mesh.renderOrder=layer;mesh.position.z=layer/1000;scene.add(mesh);return mesh;};
 for(const layer of [5,9,500])sprite(layer);
 const hidden=sprite(7);hidden.visible=false;
 const layers=flatLayers(scene);assert.deepEqual(layers,[0,5,9,500]);
 assert.deepEqual([-1,0,.005,.0085,.4,.5,2].map(z=>flatLayer(z,layers)),[-1,0,5,5,9,500,500]);
 const renderer=createParticleRenderer(THREE,scene),at=(z,additive,alpha=1)=>({position:{x:0,y:0,z},size:1,color:[1,1,1,alpha],sprite_shape:'diamond',additive});
 const samples=[at(.4,true),at(.4,false,.2),at(.4,false),at(.005,false),at(-1,false)];
 renderer.draw(samples,new THREE.OrthographicCamera(),layers);
 const particles=scene.children.filter(mesh=>mesh.isInstancedMesh),orders=particles.map(mesh=>mesh.renderOrder).sort((a,b)=>a-b);
 assert.deepEqual(orders.map(Math.floor),[-1,5,9,9,9],'also a faint one stays over layer 9');
 assert.equal(Math.max(...orders),particles.find(mesh=>mesh.material.blending!==THREE.NormalBlending)?.renderOrder??Math.max(...orders),'light last');
 const height=layer=>{const mesh=particles.find(mesh=>Math.floor(mesh.renderOrder)===layer),matrix=new THREE.Matrix4();mesh.getMatrixAt(0,matrix);return matrix.elements[14];};
 assert.ok(Math.abs(height(5)-.0055)<1e-6,'clear of the sprites of its own layer');
 assert.ok(Math.abs(height(9)-.4)<1e-6);
 assert.deepEqual(flatLayers(scene),layers,'particles are not layers themselves');
 renderer.draw(samples,new THREE.PerspectiveCamera());
 const drawn=scene.children.filter(mesh=>mesh.isInstancedMesh&&mesh.visible).map(mesh=>mesh.renderOrder);
 assert.ok(drawn.every(order=>order>=1&&order<=107),'a 3D camera keeps the order by blend and alpha');
 renderer.dispose();
});
