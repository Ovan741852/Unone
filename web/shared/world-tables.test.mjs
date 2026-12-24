import test from 'node:test';
import assert from 'node:assert/strict';
import {readObservation,releaseObservationResources} from './load-project.js';
import {InstanceReceiver,InstanceTransfer,packetBuffers} from './instance-transfer.mjs';
import {advanceTable,keepTable,keepsEntries,lastStep} from './world-tables.mjs';

// A Core that publishes what it is given and remembers which tables its reader says it holds.
function core(){
 const encoder=new TextEncoder(),module={HEAPU8:new Uint8Array(65536),named:[],_unone_web_world_tables_read:revision=>module.named.push(revision),
  _unone_web_observation_ptr:()=>32768,_unone_web_observation_len:()=>module.length};
 module.publish=value=>{const bytes=encoder.encode(JSON.stringify(value));module.HEAPU8.set(bytes,32768);module.length=bytes.length;return readObservation(module);};
 return module;
}
const mesh=(revision,offset=0)=>({format:'mesh',vertex_count:1,index_count:3,revision,memory:{vertices:{offset,byte_length:8},indices:{offset:offset+8,byte_length:4}}});
const place=x=>({transforms:[{position:{x,y:0,z:0}}],visible:true});
const tables=(revision,base,removed={})=>({format:'world-tables-v1',revision,...(base===undefined?{}:{base}),removed});

test('a reader keeps the entries that did not change, and names the revision it holds',()=>{
 const module=core();
 assert.deepEqual(module.publish({world:{frame:1,geometry3d:{a:mesh(1)}}}).world.geometry3d,{a:mesh(1)});
 const first=module.publish({world:{frame:2,geometry3d:{a:mesh(1),b:mesh(2,16)},geometry3d_placements:{a:place(0),b:place(1)}},world_tables:tables(1)}).world,kept=first.geometry3d.a;
 const second=module.publish({world:{frame:3,geometry3d:{c:mesh(3,32)},geometry3d_placements:{a:place(5)}},world_tables:tables(2,1,{geometry3d:['b'],geometry3d_placements:['b']})});
 assert(!Object.hasOwn(second,'world_tables'));
 assert.deepEqual(second.world.geometry3d,{a:mesh(1),c:mesh(3,32)});
 assert.deepEqual(second.world.geometry3d_placements,{a:place(5)});
 assert.equal(second.world.geometry3d.a,kept);assert.equal(second.world.geometry3d,first.geometry3d);
 const third=module.publish({world:{frame:4,geometry3d:{},geometry3d_placements:{}},world_tables:tables(3,2)}).world;
 assert.equal(third.geometry3d,second.world.geometry3d,'nothing changed: the same table');
 assert(keepsEntries(third.geometry3d)&&!Object.hasOwn(third,'data_textures'));
 assert.deepEqual(module.named,[0,1,2,3]);
});
test('a complete world, a gap or a released reader start over; a reply that holds no world does not',()=>{
 const module=core();
 module.publish({world:{geometry3d:{a:mesh(1)}},world_tables:tables(1)});
 assert.deepEqual(module.publish({resources:[]}),{resources:[]});
 assert.deepEqual(module.named,[1]);
 assert.throws(()=>module.publish({world:{geometry3d:{}},world_tables:tables(3,2)}),/WORLD_TABLES_MISSING/);
 assert.throws(()=>module.publish({world:{geometry3d:[]},world_tables:tables(3)}),/WORLD_TABLES_INVALID/);
 assert.throws(()=>module.publish({world:{},world_tables:{...tables(2,1),removed:{entities:['a']}}}),/WORLD_TABLES_INVALID/);
 assert.deepEqual(module.named,[1],'a refused publication names nothing');
 assert.deepEqual(module.publish({world:{geometry3d:{}},world_tables:tables(2,1)}).world.geometry3d,{a:mesh(1)});
 const whole=module.publish({world:{geometry3d:{a:mesh(1)}}}).world;
 assert(!keepsEntries(whole.geometry3d));assert.deepEqual(module.named,[1,2,0]);
 module.publish({world:{geometry3d:{a:mesh(1)}},world_tables:tables(3)});releaseObservationResources(module);
 assert.throws(()=>module.publish({world:{geometry3d:{}},world_tables:tables(4,3)}),/WORLD_TABLES_MISSING/);
});
test('the worker sends changed entries with copies of their bytes, and the page holds the rest',()=>{
 const heap=new Uint8Array(256).map((_,i)=>i),worker=new InstanceTransfer(),page=new InstanceReceiver();
 const cross=world=>{const packet=worker.encode({world},heap.buffer);return {packet,world:page.accept(structuredClone(packet,{transfer:packetBuffers(packet)})).world};};
 const meshes=keepTable({a:mesh(1),b:mesh(2,16)}),copies=keepTable({a:{count:1,revision:1,memory:{offset:64,byte_length:4}}}),places=keepTable({a:place(0),b:place(1)});
 const first=cross({frame:1,geometry3d:meshes,geometry3d_instances:copies,geometry3d_placements:places});
 assert.equal(first.packet.updates.length,5);
 const bytes=(world,id,part)=>[...new Uint8Array(page.memory({memory:world.geometry3d[id].memory[part]}))];
 assert.deepEqual(bytes(first.world,'b','vertices'),[16,17,18,19,20,21,22,23]);assert.deepEqual(first.world.geometry3d_placements,{a:place(0),b:place(1)});
 const same=cross({frame:2,geometry3d:meshes,geometry3d_instances:copies,geometry3d_placements:places});
 assert.equal(same.packet.updates.length,0);assert.equal(same.world.geometry3d,first.world.geometry3d);assert.equal(same.world.frame,2);
 advanceTable(meshes,{b:mesh(3,32)},['a']);advanceTable(copies,{},['a']);
 const next=cross({frame:3,geometry3d:meshes,geometry3d_instances:copies,geometry3d_placements:places});
 assert.equal(next.packet.updates.length,2);assert.deepEqual(Object.keys(next.world.geometry3d),['b']);assert.deepEqual(next.world.geometry3d_instances,{});
 assert.deepEqual(bytes(next.world,'b','vertices'),[32,33,34,35,36,37,38,39]);
 assert.equal(next.world.geometry3d_placements,first.world.geometry3d_placements);
 assert.deepEqual([...page.buffers.keys()].sort(),['geometry3d:indices:b','geometry3d:vertices:b'],'the buffers of a gone mesh go with it');
 // A complete world in between, as a developer request answers, and back.
 const plain=cross({frame:4,geometry3d:{b:mesh(3,32)}});assert.deepEqual(bytes(plain.world,'b','indices'),[40,41,42,43]);
 const back=cross({frame:5,geometry3d:meshes});assert.deepEqual(bytes(back.world,'b','indices'),[40,41,42,43]);
 // Two steps between packets: the whole table crosses, and what went in the first of them is gone.
 advanceTable(meshes,{c:mesh(4)},['b']);advanceTable(meshes,{d:mesh(5)});
 const twice=cross({frame:6,geometry3d:meshes});assert.deepEqual(Object.keys(twice.world.geometry3d),['c','d']);assert.equal(page.buffers.size,4);
 // The last entry goes: a world without the table takes its buffers along.
 advanceTable(meshes,{},['c','d']);cross({frame:7});assert.equal(page.buffers.size,0);
 advanceTable(meshes,{e:mesh(6)});assert.deepEqual(Object.keys(cross({frame:8,geometry3d:meshes}).world.geometry3d),['e']);
 worker.reset();cross({frame:0});assert.equal(page.buffers.size,0,'a reload retires every buffer');
});
test('the page refuses a difference from a table it does not hold',()=>{
 const worker=new InstanceTransfer(),page=new InstanceReceiver(),heap=new ArrayBuffer(64),table=keepTable({a:place(0)});
 worker.encode({world:{geometry3d_placements:table}},heap);
 advanceTable(table,{a:place(1)});const packet=worker.encode({world:{geometry3d_placements:table}},heap);
 assert.throws(()=>page.accept(packet),/TRANSFER_TABLES_MISSING/);
});
test('a table moves on in place and tells its last step',()=>{
 const a={},b={},table=keepTable({a,b}),first=lastStep(table);
 assert.deepEqual([first.base,first.changed],[0,table]);
 advanceTable(table,{});assert.equal(lastStep(table),first,'nothing changed');
 const changed=JSON.parse('{"b":{},"__proto__":{"x":1}}');advanceTable(table,changed,['a']);
 assert.deepEqual(Object.keys(table),['b','__proto__']);assert.equal(Object.getPrototypeOf(table),Object.prototype);
 assert.deepEqual(lastStep(table),{generation:first.generation+1,base:first.generation,changed,removed:['a']});
 assert(!keepsEntries({})&&!keepsEntries(null)&&!keepsEntries(undefined));
});
