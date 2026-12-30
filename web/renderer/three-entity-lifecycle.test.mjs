import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.player.min.js';
import {createMeshEntityRenderer} from './mesh-entities.js';
import {createWorldAssets} from './world-assets.js';
import {createWorldSprites} from './world-sprites.js';

function plainSprites(limits){
 const root=new THREE.Group(),size={width:2,height:2};
 const pictures={acquire:id=>({state:'ready',image:{...size,id},promise:Promise.resolve(),release(){}})};
 const specs=new Map(['hero','other'].map(id=>[id,{id,kind:'texture2d'}]));
 const assets=createWorldAssets(THREE,{getImageAssets:()=>pictures,textureCache:limits});
 // No catalog is granted, so sprites ask the assets for their textures themselves.
 const sprites=createWorldSprites(THREE,{debug:{}},{root,backend:'webgl',assets,getImageAssets:()=>pictures});
 const draw=entities=>{assets.begin();sprites.draw({entities},specs);assets.cache.sweep();};
 const entity=(id,visible=true,asset='hero')=>({[id]:{id,transform:{x:0,y:0},sprite:{asset,visible}}});
 const meshOf=asset=>root.children.find(mesh=>mesh.material.map?.source.data.id===asset);
 return {root,assets,sprites,draw,entity,meshOf};
}

test('sprites release despawned entities and preserve temporarily hidden ones',()=>{
 const {root,draw,entity,sprites}=plainSprites();let disposed=0;
 for(let i=0;i<500;i++){
  const id='spawn-'+i;draw(entity(id));
  const [mesh]=root.children;mesh.material.addEventListener('dispose',()=>disposed++);assert.equal(mesh.visible,true);assert.ok(mesh.material.map);
  draw(entity(id,false));
  assert.deepEqual(root.children,[mesh]);assert.equal(mesh.visible,false);assert.equal(disposed,i,'invisible existing entity retains its reusable material');
  draw({});
  assert.equal(root.children.length,0);assert.equal(disposed,i+1);
 }
 sprites.dispose();
});

test('a hidden sprite lets go of its texture before the cache may',()=>{
 const {assets,draw,entity,meshOf}=plainSprites({max_idle_bytes:0});
 draw({...entity('visible',true,'hero'),...entity('hidden',true,'other')});
 const visible=meshOf('hero'),hidden=meshOf('other'),shown=visible.material.map,seen=[];
 hidden.material.map.addEventListener('dispose',()=>seen.push(hidden.material.map));
 draw({...entity('visible',true,'hero'),...entity('hidden',false,'other')});
 assert.equal(visible.visible,true);assert.equal(visible.material.map,shown);
 assert.equal(hidden.visible,false);assert.deepEqual(seen,[null],'gone from the material when its texture is released');
 assert.equal(assets.cache.metrics().entries,1);
});

test('clearing takes every sprite off its texture and its own shader, and leaves the sprite',()=>{
 const {root,assets,sprites,draw,entity,meshOf}=plainSprites();draw(entity('one'));
 const mesh=meshOf('hero'),{material}=mesh,texture=material.map;let disposed=0;texture.addEventListener('dispose',()=>disposed++);
 mesh.material=new THREE.MeshBasicMaterial();
 for(let i=0;i<2;i++){sprites.clear();assets.clear();}
 assert.equal(disposed,1);assert.equal(mesh.material,material);assert.equal(material.map,null);assert.deepEqual(root.children,[mesh]);
 draw(entity('one'));assert.ok(material.map);assert.notEqual(material.map,texture);
});

test('mesh entities draw as one instanced batch per asset and release idle batches without touching shared asset meshes',()=>{
 const scene=new THREE.Scene(),assetGeometry=new THREE.BoxGeometry(),assetMaterial=new THREE.MeshBasicMaterial();let assetDisposes=0;
 assetGeometry.addEventListener('dispose',()=>assetDisposes++);assetMaterial.addEventListener('dispose',()=>assetDisposes++);
 const meshes=createMeshEntityRenderer(THREE,scene,id=>id==='actor'?{geometry:assetGeometry,material:assetMaterial}:{geometry:null});
 const t=(x)=>({position:{x,y:0,z:0},rotation:{x:0,y:0,z:0},scale:{x:1,y:1,z:1}}),entity=(asset,x,visible=true)=>({mesh3d:{asset,visible},transform3d:t(x)});
 const entities={};for(let i=0;i<300;i++)entities['b'+i]=entity(i%2?'mesh://primitive/sphere':'mesh://primitive/box',i);entities.a=entity('actor',1);entities.hidden=entity('actor',2,false);
 assert.equal(meshes.draw({entities},true,new Map()),false);
 assert.equal(scene.children.length,3);assert.equal(meshes.batches,3);assert.equal(meshes.count,301);
 const box=scene.children.find(m=>m.geometry.type==='BoxGeometry'&&m.material.type==='MeshNormalMaterial');assert.equal(box.count,150);
 assert.equal(box.instanceMatrix.array[12],0);assert.equal(box.instanceMatrix.array[16+12],2,'second box packs its own translation');
 assert.equal(meshes.draw({entities:{p:entity('pending',0)}},true,new Map()),true,'loading asset reports pending');
 for(let i=0;i<=120;i++)meshes.draw({entities:{}},true,new Map());
 assert.equal(scene.children.length,0,'idle batches are released');assert.equal(assetDisposes,0,'asset mesh resources stay with their owner');
 meshes.draw({entities},true,new Map());meshes.clear();assert.equal(scene.children.length,0);assert.equal(assetDisposes,0);
});
