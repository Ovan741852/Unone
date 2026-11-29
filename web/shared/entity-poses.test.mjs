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
