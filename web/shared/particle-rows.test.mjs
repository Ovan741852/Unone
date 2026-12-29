import test from 'node:test';
import assert from 'node:assert/strict';
import {PARTICLE_VALUES,ParticleRows,particleLayers,particleRecords,restoreParticles} from './particle-rows.mjs';
import {InstanceReceiver,InstanceTransfer,packetBuffers} from './instance-transfer.mjs';
const none=[NaN,NaN];
const styles=()=>[{id:'particle_1/spark',instance:'particle_1',emitter:'spark',sprite_shape:'streak',additive:true},
 {id:'particle_2:3/smoke',instance:'particle_2',emitter:'smoke',sprite_shape:'soft_circle',texture:'texture://smoke',additive:false}];
const rows=()=>[0,7, 1.5,-2,.25, .3, 1,.5,.25,.75, 0,0, ...none, ...none,...none, ...none,...none, 250.25,
 1,2, 4,5,6, .9, 0,0,0,1, .4,.5, .2,.1, 0,.5,.25,.5, .25,.5,.25,.5, NaN];
// What the complete JSON holds for the same two particles: defaults left out.
const complete=[{id:'particle_1/spark/7',instance:'particle_1',emitter:'spark',position:{x:1.5,y:-2,z:.25},size:.3,color:[1,.5,.25,.75],sprite_shape:'streak',additive:true},
 {id:'particle_2:3/smoke/2',instance:'particle_2',emitter:'smoke',position:{x:4,y:5,z:6},size:.9,color:[0,0,0,1],rotation:.4,texture:'texture://smoke',uv:[0,.5,.25,.5],uv_next:[.25,.5,.25,.5],frame_blend:.5,erosion:[.2,.1],additive:false}];
function published(change={}){
 const heap=new ArrayBuffer(4096),values=rows();new Float64Array(heap,64,values.length).set(values);
 return {module:{HEAPU8:new Uint8Array(heap)},value:{world:{frame:1,particles:[]},particle_rows:{format:'particle-rows-memory-v1',count:2,styles:styles(),rows:{offset:64,byte_length:values.length*8},...change}}};
}
test('rows restore to the records of the complete JSON, each readable without its wire',()=>{
 const {module,value}=published(),restored=restoreParticles(module,value);
 assert.equal(restored.particle_rows,undefined);assert.deepEqual(JSON.parse(JSON.stringify(restored.world.particles)),complete);
 const [spark,smoke]=restored.world.particles;module.HEAPU8.fill(0);
 assert.deepEqual([spark.id,spark.sprite_shape,spark.texture,spark.uv,spark.erosion],['particle_1/spark/7','streak',undefined,undefined,undefined]);
 assert.deepEqual([spark.place,smoke.place],[250.25,undefined],'beside the complete JSON');
 assert.deepEqual(smoke.position,{x:4,y:5,z:6},'nothing reads WebAssembly memory later');
});
test('an observation without rows is untouched and a malformed descriptor is refused',()=>{
 const plain={world:{particles:[{id:'a'}]}};assert.equal(restoreParticles({},plain),plain);assert.deepEqual(plain.world.particles,[{id:'a'}]);
 for(const change of [{format:'other'},{count:3},{count:0},{rows:{offset:60,byte_length:PARTICLE_VALUES*16}},{rows:{offset:4096,byte_length:PARTICLE_VALUES*16}},{styles:[{id:'x'}]},{styles:styles().map(style=>({...style,layer:'world'}))},{styles:[]}]){
  const {module,value}=published(change);assert.throws(()=>restoreParticles(module,value),/PARTICLE_TRANSPORT_INVALID/,JSON.stringify(change));
 }
});
test('a Worker passes the rows on as one transferred buffer and the page makes the records',()=>{
 const {module,value}=published(),restored=restoreParticles(module,value,{rows:true});
 assert(restored.world.particles instanceof ParticleRows);
 const packet=new InstanceTransfer().encode(restored,module.HEAPU8.buffer);
 assert.equal(Object.hasOwn(packet.value.world,'particles'),false);
 const buffers=packetBuffers(packet);assert.deepEqual(buffers.map(buffer=>buffer.byteLength),[PARTICLE_VALUES*16]);
 const received=new InstanceReceiver().accept(structuredClone(packet,{transfer:buffers}));
 assert.deepEqual(JSON.parse(JSON.stringify(received.world.particles)),complete);
 assert.deepEqual(JSON.parse(JSON.stringify(particleRecords(new ParticleRows(styles(),Float64Array.from(rows()))))),complete);
});
// The engine lists what is drawn above the UI after the world's particles.
const overlaid=()=>[styles()[0],{...styles()[1],layer:'overlay'}],completeOverlaid=[complete[0],{...complete[1],layer:'overlay'}];
test('what is drawn above the UI stays rows, and the complete list is there for who reads it',()=>{
 const check=world=>{
  const own=Object.getOwnPropertyDescriptor(world,'particles');assert.equal(typeof own.get,'function','no record is made for a frame that only draws');
  const {particles,overlay}=particleLayers(world);assert.deepEqual(JSON.parse(JSON.stringify(particles)),[complete[0]]);
  assert.deepEqual([...overlay.rows],rows().slice(PARTICLE_VALUES));assert.equal(overlay.styles[overlay.rows[0]].layer,'overlay');
  assert.equal(particleLayers(world).overlay,overlay,'one publication, one identity');
  const copy={...world,ui:null};assert.equal(particleLayers(copy).overlay,overlay);
  assert.deepEqual(JSON.parse(JSON.stringify(copy.particles)),completeOverlaid);assert.deepEqual(JSON.parse(JSON.stringify(world)).particles,completeOverlaid);
 };
 const {module,value}=published({styles:overlaid()}),restored=restoreParticles(module,value);module.HEAPU8.fill(0);check(restored.world);
 const worker=published({styles:overlaid()}),packet=new InstanceTransfer().encode(restoreParticles(worker.module,worker.value,{rows:true}),worker.module.HEAPU8.buffer);
 check(new InstanceReceiver().accept(structuredClone(packet,{transfer:packetBuffers(packet)})).world);
});
test('the complete JSON is split the same way, once per list',()=>{
 const world={particles:structuredClone(completeOverlaid)},{particles,overlay}=particleLayers(world);
 assert.deepEqual(particles,[complete[0]]);assert.deepEqual([...overlay.rows].slice(1),[0,...rows().slice(PARTICLE_VALUES+2)]);assert.equal(overlay.styles[0].texture,'texture://smoke');
 assert.equal(particleLayers({...world}).overlay,overlay);
 const bare=particleLayers({particles:[{...complete[0],layer:'overlay'}]}).overlay.rows;
 assert.deepEqual([...bare],[0,0,1.5,-2,.25,.3,1,.5,.25,.75,0,0,...Array(11).fill(NaN)],'left-out fields are their defaults');
 for(const empty of [undefined,{},{particles:[]},{particles:complete}])assert.equal(particleLayers(empty).overlay,null);
});
