import test from 'node:test';
import assert from 'node:assert/strict';
import * as THREE from '../vendor/three/three.player.min.js';
import { createSpriteBatcher } from './sprite-batches.js';

function fixture(count) {
  const root = new THREE.Group();
  const otherWorld = new THREE.Group();
  const plane = new THREE.PlaneGeometry(1,1);
  const textures = [new THREE.Texture(),new THREE.Texture()];
  const records = new Map();
  const sprites = Array.from({length:count},(_, index) => {
    const material = new THREE.MeshBasicMaterial({ map:textures[index%2], transparent:true });
    const mesh = new THREE.Mesh(plane,material);
    mesh.position.set(index,0,.003);
    mesh.renderOrder = 3;
    root.add(mesh);
    return {mesh,material,committedSignature:'basic',cellCheck:{u:0,v:0,du:1,dv:1}};
  });
  for(const [index,sprite] of sprites.entries())records.set(index,sprite);
  const batcher = createSpriteBatcher(THREE,root,otherWorld,records,plane);
  function draw(eligible=true) {
    for(const sprite of sprites)sprite.mesh.visible=true;
    batcher.draw(eligible,{position:{x:0,y:0}});
    return root.children.find(child=>child.geometry.isInstancedBufferGeometry);
  }
  return {root,otherWorld,plane,textures,records,sprites,batcher,draw};
}

test('ordinary transparent instances preserve the retained mesh order and reuse storage',()=>{
  const f=fixture(50);
  // Publication encounter order may change even when mesh IDs stay allocated.
  const first=f.records.get(0);
  f.records.delete(0);f.records.set(0,first);
  const batch=f.draw();
  assert.equal(batch.renderOrder,3);
  assert.equal(batch.geometry.instanceCount,50);
  assert(f.sprites.every(sprite=>!sprite.mesh.visible));
  const offset=batch.geometry.getAttribute('unoneOffset');
  const sampler=batch.geometry.getAttribute('unoneSampler');
  const even=sampler.getX(0),odd=sampler.getX(1);
  assert.notEqual(even,odd);
  for(let index=0;index<50;index++){
    assert.equal(offset.getX(index),index);
    assert.equal(sampler.getX(index),index%2===0?even:odd);
  }
  f.sprites[12].mesh.position.x=99;
  assert.equal(f.draw().geometry.getAttribute('unoneOffset'),offset);
  assert.equal(offset.getX(12),99);
  let releases=0;batch.geometry.addEventListener('dispose',()=>++releases);
  assert.equal(f.draw(false),undefined);
  assert.equal(releases,1);
  assert(f.sprites.every(sprite=>sprite.mesh.visible));
  assert.equal(batch.material.map,null);
});

test('another same-layer object at the same depth and shader sprites keep their own draws',()=>{
  const f=fixture(40);
  const material=new THREE.MeshBasicMaterial({transparent:true});
  const peer=new THREE.Mesh(f.plane,material);
  peer.renderOrder=3;
  peer.position.z=.003;
  f.otherWorld.add(peer);
  assert.equal(f.draw(),undefined);
  assert(f.sprites.every(sprite=>sprite.mesh.visible));
  peer.position.z=.008;
  assert.equal(f.draw().geometry.instanceCount,40);
  f.sprites[12].committedSignature='custom shader';
  assert.equal(f.draw(),undefined);
  assert(f.sprites.every(sprite=>sprite.mesh.visible));
  f.sprites[12].committedSignature='basic';
  f.sprites[12].mesh.scale.x=-1;
  assert.equal(f.draw(),undefined,'Three flips the front face for this individual mirrored mesh');
  assert(f.sprites.every(sprite=>sprite.mesh.visible));
});

test('packed meshes are hidden only until restore, so a record the presentation skips is still drawn',()=>{
  const f=fixture(40);
  const camera={position:{x:0,y:0}};
  f.batcher.draw(true,camera);
  assert(f.sprites.every(sprite=>!sprite.mesh.visible));
  f.batcher.restore();
  assert(f.sprites.every(sprite=>sprite.mesh.visible),'the submission is over: presentation visibility is back');
  // The presentation re-adopts every record but one, whose next picture is still loading:
  // it touches nothing on that record, which must keep its committed picture in the batch.
  const pending=f.sprites[7];
  for(const sprite of f.sprites)if(sprite!==pending)sprite.mesh.visible=true;
  f.batcher.draw(true,camera);
  const batch=f.root.children.find(child=>child.geometry.isInstancedBufferGeometry);
  assert.equal(batch.geometry.instanceCount,40);
  f.batcher.restore();
  assert(pending.mesh.visible);
  // A record the presentation deliberately hid this frame stays hidden and leaves the batch.
  f.sprites[3].mesh.visible=false;
  f.batcher.draw(true,camera);
  assert.equal(batch.geometry.instanceCount,39);
  f.batcher.restore();
  assert.equal(f.sprites[3].mesh.visible,false);
  // Leaving the batched path restores nothing it did not hide.
  f.batcher.draw(false,camera);
  assert.equal(f.sprites[3].mesh.visible,false);
  assert(f.sprites.filter(sprite=>sprite!==f.sprites[3]).every(sprite=>sprite.mesh.visible));
});

test('a layer with more textures than one batch is cut into ordered runs, short runs keep their meshes',()=>{
  const f=fixture(60);
  // 20 textures: a new texture every third sprite, so each run of 8 textures spans 24 sprites.
  const textures=Array.from({length:20},()=>new THREE.Texture());
  f.sprites.forEach((sprite,index)=>{sprite.material.map=textures[Math.floor(index/3)];sprite.mesh.position.z=.003+index*1e-9;});
  f.draw();
  const batches=f.root.children.filter(child=>child.geometry.isInstancedBufferGeometry).sort((a,b)=>a.position.z-b.position.z);
  assert.deepEqual(batches.map(batch=>batch.geometry.instanceCount),[24,24,12]);
  const firstOffsets=batches.map(batch=>batch.geometry.getAttribute('unoneOffset').getX(0));
  assert.deepEqual(firstOffsets,[0,24,48],'runs follow painter order');
  assert(batches[0].position.z<batches[1].position.z&&batches[1].position.z<batches[2].position.z);
  for(const batch of batches)assert(new Set(Array.from({length:batch.geometry.instanceCount},(_,i)=>batch.geometry.getAttribute('unoneSampler').getX(i))).size<=8);
  assert(f.sprites.every(sprite=>!sprite.mesh.visible));
  f.batcher.restore();
  // A run shorter than MIN_RUN at the end (two sprites with two new textures) keeps its meshes.
  const tail=[new THREE.Texture(),new THREE.Texture()];
  f.sprites.forEach((sprite,index)=>{sprite.material.map=index<48?textures[Math.floor(index/3)]:index<50?tail[index-48]:textures[0];sprite.mesh.visible=index<50;});
  for(const sprite of f.sprites.slice(50))f.records.delete(f.sprites.indexOf(sprite));
  f.batcher.draw(true,{position:{x:0,y:0}});
  const after=f.root.children.filter(child=>child.geometry.isInstancedBufferGeometry).sort((a,b)=>a.position.z-b.position.z);
  assert.deepEqual(after.map(batch=>batch.geometry.instanceCount),[24,24]);
  assert(f.sprites.slice(0,48).every(sprite=>!sprite.mesh.visible));
  assert(f.sprites[48].mesh.visible&&f.sprites[49].mesh.visible,'the short tail stays individual draws');
  f.batcher.restore();
  for(const [index,sprite] of f.sprites.entries())f.records.set(index,sprite);
  // Back to one texture pair: the extra run batches are released.
  f.sprites.forEach((sprite,index)=>{sprite.material.map=f.textures[index%2];});
  f.draw();
  assert.equal(f.root.children.filter(child=>child.geometry.isInstancedBufferGeometry).length,1);
  f.batcher.restore();
});

test('batched instances carry the opacity of each sprite, mirror its cell and follow the order inside the layer',()=>{
  const f=fixture(40);
  const camera={position:{x:0,y:0}};
  // Orders sit in the layer band as depth; reverse them so the sort must reorder.
  f.sprites.forEach((sprite,index)=>{sprite.mesh.position.z=.003+(40-index)*1e-9;});
  f.sprites[5].material.opacity=.4;
  f.sprites[7].desired={sprite:{flip_x:true}};
  const batch=f.draw();
  const offset=batch.geometry.getAttribute('unoneOffset'),alpha=batch.geometry.getAttribute('unoneAlpha'),uv=batch.geometry.getAttribute('unoneUvRect');
  for(let i=0;i<40;i++)assert.equal(offset.getX(i),39-i,'lower depth (order) draws first');
  const slot=index=>39-index;
  assert.ok(Math.abs(alpha.getX(slot(5))-.4)<1e-6);assert.equal(alpha.getX(slot(6)),1);
  assert.deepEqual([uv.getX(slot(7)),uv.getZ(slot(7))],[1,0],'a mirrored cell swaps its left and right edges');
  assert.deepEqual([uv.getX(slot(6)),uv.getZ(slot(6))],[0,1]);
  f.batcher.restore();
});
