import assert from 'node:assert/strict';
import {test} from 'node:test';
import {restoreEntityPoses} from './entity-poses.mjs';
const baseSprite={asset:'texture://crowd/兵',size:{x:1.2,y:1.8},visible:true,layer:3,sheet:{columns:2,rows:1},frame:1};
const complex={id:'leader',name:'舵手',transform:{x:0,y:0},rotation:0,scale:{x:1,y:1},transform3d:null,
 sprite:baseSprite,shader_material:'water_bloom',mesh3d:null,rigidbody:null};
function fixture(){
 const HEAPU8=new Uint8Array(16000),ids=['__proto__','leader',...Array.from({length:63},(_,i)=>'soldier_'+i)];
 const pack=ids.filter(x=>x!=='leader'),metadata=new TextEncoder().encode(JSON.stringify({ids,styles:[{name:'護衛',sprite:baseSprite},{sprite:baseSprite}]}));
 HEAPU8.set(metadata,32);
 const poses=new Float64Array(HEAPU8.buffer,4096,pack.length*6);
 const expected={};
 for(let i=0;i<pack.length;i++){
  const id=pack[i],x=i/7,y=-i/13,rotation=i*.19,sx=1.25,sy=.8;
  const style=i%2;
  poses.set([style,x,y,rotation,sx,sy],i*6);
  const entity={id,name:style?id:'護衛',transform:{x,y},rotation,scale:{x:sx,y:sy},transform3d:null,sprite:baseSprite,mesh3d:null,rigidbody:null};
  if(id==='__proto__')Object.defineProperty(expected,id,{value:entity,enumerable:true});
  else expected[id]=entity;
 }
 expected.leader=complex;
 return {module:{HEAPU8},poses,expected,ids,value:{world:{frame:400,entities:{leader:complex}},
  entity_poses:{format:'entity-sprite-poses-memory-v1',count:pack.length,
   metadata:{offset:32,byte_length:metadata.length},poses:{offset:4096,byte_length:poses.byteLength}}}};
}
test('mixed compact 2D sprite poses reconstruct exact immutable fields alongside normal entities',()=>{
 const {module,expected,value,ids}=fixture();
 const restored=restoreEntityPoses(module,value);
 assert(!Object.hasOwn(restored,'entity_poses'));
 assert.deepEqual(restored.world.entities,expected);
 assert.deepEqual(Object.keys(restored.world.entities),ids);
 assert.equal(Object.getPrototypeOf(restored.world.entities),Object.prototype);
 assert.equal(restored.world.entities.soldier_0.sprite,restored.world.entities.soldier_2.sprite);
 assert(Object.isFrozen(restored.world.entities.soldier_0.transform));
 assert(Object.isFrozen(restored.world.entities.soldier_0.sprite.sheet));
 module.HEAPU8.fill(0);
 assert.deepEqual(restored.world.entities,expected);
});
test('invalid memory, shape or pose cannot overwrite a complete entity map',()=>{
 for(const corrupt of [
  ({value})=>value.entity_poses.poses.offset++,
  ({value})=>value.entity_poses.metadata.byte_length=16001,
  ({poses})=>poses[12]=1.25,
  ({poses})=>poses[28]=NaN,
 ]){
  const input=fixture(),original=input.value.world.entities;
  corrupt(input);
  assert.throws(()=>restoreEntityPoses(input.module,input.value),/ENTITY_TRANSPORT_INVALID/);
  assert.equal(input.value.world.entities,original);
 }
});
test('legacy world and detached responses stay unchanged',()=>{
 const fixture={world:{entities:{leader:complex}}};
 assert.equal(restoreEntityPoses({},fixture),fixture);
 const plan={revision:12};
 assert.equal(restoreEntityPoses({},plan),plan);
});
test('unchanged revisions reuse decoded metadata, entity objects and the whole map',()=>{
 const first=fixture(),module=first.module;
 const tick=(revision,metadataRevision,change)=>{
  const input=fixture();
  module.HEAPU8.set(input.module.HEAPU8);
  change?.(new Float64Array(module.HEAPU8.buffer,4096,input.poses.length));
  input.value.entity_poses.revision=revision;input.value.entity_poses.metadata_revision=metadataRevision;
  return restoreEntityPoses(module,input.value).world.entities;
 };
 const a=tick('10','9');
 // The same revision: WASM memory is not read again, and the remainder is a fresh JSON object.
 module.HEAPU8.fill(0);
 const b=tick('10','9');
 assert.deepEqual(b,first.expected);
 assert.equal(b.soldier_0,a.soldier_0);
 // A moved soldier with unchanged metadata: only its object is rebuilt, metadata is not parsed.
 const c=tick('11','9',poses=>{poses[1]=99;});
 assert.equal(c.__proto__.transform.x,99,'pose index 0 is the first packed id');
 assert.notEqual(c.__proto__,a.__proto__);
 assert.equal(c.soldier_0,a.soldier_0);
 // Corrupt metadata under an unchanged metadata revision is never parsed.
 const d=(()=>{const input=fixture();module.HEAPU8.set(input.module.HEAPU8);module.HEAPU8.fill(0x7b,32,96);
  input.value.entity_poses.revision='12';input.value.entity_poses.metadata_revision='9';
  return restoreEntityPoses(module,input.value).world.entities;})();
 assert.equal(d.soldier_0,a.soldier_0);
 // A new metadata revision parses again and rebuilds every packed entity.
 const e=tick('14','13');
 assert.deepEqual(e,first.expected);
 assert.notEqual(e.soldier_0,a.soldier_0);
});
test('revisions arrive together and as positive decimal strings',()=>{
 for(const [revision,metadataRevision] of [['1',undefined],[undefined,'1'],[1,'1'],['01','1'],['1','x']]){
  const input=fixture();
  input.value.entity_poses.revision=revision;input.value.entity_poses.metadata_revision=metadataRevision;
  assert.throws(()=>restoreEntityPoses(input.module,input.value),/ENTITY_TRANSPORT_INVALID/);
 }
});
