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
  for(let index=0;index<50;index++){
    assert.equal(offset.getX(index),index);
    assert.equal(sampler.getX(index),index%2===0?1:0);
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
