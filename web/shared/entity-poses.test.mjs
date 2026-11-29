import assert from 'node:assert/strict';
import {test} from 'node:test';
import {restoreEntityPoses} from './entity-poses.mjs';
const baseSprite={asset:'texture://crowd/兵',size:{x:1.2,y:1.8},visible:true,layer:3,sheet:{columns:2,rows:1},frame:1};
// What a style carries: frame and order travel with each pose.
const styleSprite={asset:'texture://crowd/兵',size:{x:1.2,y:1.8},visible:true,layer:3,sheet:{columns:2,rows:1},opacity:.5,flip_x:true};
const complex={id:'leader',name:'舵手',transform:{x:0,y:0},rotation:0,scale:{x:1,y:1},transform3d:null,
 sprite:baseSprite,shader_material:'water_bloom',mesh3d:null,rigidbody:null};
function fixture(){
 const HEAPU8=new Uint8Array(16000),ids=['__proto__','leader',...Array.from({length:63},(_,i)=>'soldier_'+i)];
 const pack=ids.filter(x=>x!=='leader'),metadata=new TextEncoder().encode(JSON.stringify({ids,styles:[{name:'護衛',sprite:styleSprite},{sprite:styleSprite}]}));
 HEAPU8.set(metadata,32);
 const poses=new Float64Array(HEAPU8.buffer,4096,pack.length*8);
 const expected={};
 for(let i=0;i<pack.length;i++){
  const id=pack[i],x=i/7,y=-i/13,rotation=i*.19,sx=1.25,sy=.8;
  const style=i%2,frame=i%4===1?1:0,order=i===5?2.5:0;
  poses.set([style,x,y,rotation,sx,sy,frame,order],i*8);
  const sprite={...styleSprite,...(frame?{frame}:{}),...(order?{order}:{})};
  const entity={id,name:style?id:'護衛',transform:{x,y},rotation,scale:{x:sx,y:sy},transform3d:null,sprite,mesh3d:null,rigidbody:null};
  if(id==='__proto__')Object.defineProperty(expected,id,{value:entity,enumerable:true});
  else expected[id]=entity;
 }
 expected.leader=complex;
 return {module:{HEAPU8},poses,expected,ids,value:{world:{frame:400,entities:{leader:complex}},
  entity_poses:{format:'entity-sprite-poses-memory-v2',count:pack.length,
   metadata:{offset:32,byte_length:metadata.length},poses:{offset:4096,byte_length:poses.byteLength}}}};
}
test('mixed compact 2D sprite poses reconstruct exact immutable fields alongside normal entities',()=>{
 const {module,expected,value,ids}=fixture();
 const restored=restoreEntityPoses(module,value);
 assert(!Object.hasOwn(restored,'entity_poses'));
 assert.deepEqual(restored.world.entities,expected);
 assert.deepEqual(Object.keys(restored.world.entities),ids);
 assert.equal(Object.getPrototypeOf(restored.world.entities),Object.prototype);
 // Zero frame and order share the style's sprite; an animated or ordered one has its own.
 assert.equal(restored.world.entities.soldier_1.sprite,restored.world.entities.soldier_3.sprite);
 assert.equal(restored.world.entities.soldier_0.sprite.frame,1);assert.equal(restored.world.entities.soldier_4.sprite.order,2.5);
 assert(Object.isFrozen(restored.world.entities.soldier_0.sprite));
 assert(Object.isFrozen(restored.world.entities.soldier_0.transform));
 assert(Object.isFrozen(restored.world.entities.soldier_0.sprite.sheet));
 module.HEAPU8.fill(0);
 assert.deepEqual(restored.world.entities,expected);
});
test('invalid memory, shape or pose cannot overwrite a complete entity map',()=>{
 for(const corrupt of [
  ({value})=>value.entity_poses.poses.offset++,
  ({value})=>value.entity_poses.metadata.byte_length=16001,
  ({poses})=>poses[16]=1.25,
  ({poses})=>poses[14]=.5,
  ({poses})=>poses[15]=Infinity,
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
test('hidden sprites ride in the metadata and are reused while it is unchanged',()=>{
 const HEAPU8=new Uint8Array(16000),module={HEAPU8};
 const ids=Array.from({length:70},(_,i)=>'s_'+String(i).padStart(2,'0'));
 const hiddenStyle={...styleSprite,visible:false};
 const still=ids.slice(0,66).map((id,index)=>[index,[1,index,-index,0,1,1,0,0]]);
 const write=(stillEntries,visibleCount,revision,metadataRevision,x=0)=>{
  const metadata=new TextEncoder().encode(JSON.stringify({ids,styles:[{sprite:styleSprite},{sprite:hiddenStyle}],still:stillEntries}));
  HEAPU8.fill(0);HEAPU8.set(metadata,32);
  const poses=new Float64Array(HEAPU8.buffer,8192,visibleCount*8);
  for(let i=0;i<visibleCount;i++)poses.set([0,x+i,2,0,1,1,0,0],i*8);
  return restoreEntityPoses(module,{world:{entities:{}},entity_poses:{format:'entity-sprite-poses-memory-v2',count:visibleCount,
   revision,metadata_revision:metadataRevision,metadata:{offset:32,byte_length:metadata.length},
   poses:{offset:8192,byte_length:visibleCount*64}}}).world.entities;
 };
 const a=write(still,4,'5','4');
 assert.deepEqual(Object.keys(a),ids);
 assert.equal(a.s_00.sprite.visible,false);assert.deepEqual(a.s_03.transform,{x:3,y:-3});
 assert.equal(a.s_66.sprite.visible,true);assert.equal(a.s_66.transform.x,0);
 // A visible pose moves: the metadata is not parsed again, and every hidden object is kept.
 const b=write(still,4,'6','4',10);
 assert.equal(b.s_66.transform.x,10);assert.equal(b.s_00,a.s_00);assert.equal(b.s_65,a.s_65);
 // Nothing visible at all is a valid crowd.
 const allHidden=ids.map((id,index)=>[index,[1,index,0,0,1,1,0,0]]);
 const c=write(allHidden,0,'8','7');
 assert.equal(Object.keys(c).length,70);assert.equal(c.s_69.sprite.visible,false);
 // Out-of-order, duplicate or out-of-range indices, or a count that does not add up, are rejected.
 for(const bad of [[still[1],still[0],...still.slice(2)],[still[0],still[0],...still.slice(2)],[...still.slice(0,65),[70,[1,0,0,0,1,1,0,0]]]]){
  assert.throws(()=>write(bad,4,'9','9'),/ENTITY_TRANSPORT_INVALID/);
 }
 assert.throws(()=>write(still,3,'10','10'),/ENTITY_TRANSPORT_INVALID/);
});
test('revisions arrive together and as positive decimal strings',()=>{
 for(const [revision,metadataRevision] of [['1',undefined],[undefined,'1'],[1,'1'],['01','1'],['1','x']]){
  const input=fixture();
  input.value.entity_poses.revision=revision;input.value.entity_poses.metadata_revision=metadataRevision;
  assert.throws(()=>restoreEntityPoses(input.module,input.value),/ENTITY_TRANSPORT_INVALID/);
 }
});
