import test from 'node:test';
import assert from 'node:assert/strict';
import {InstanceTransfer,InstanceReceiver} from './instance-transfer.mjs';
import {keepsEntries} from './world-tables.mjs';
test('delta transfer preserves source pointers and recycles replaced buffers',()=>{
 const t=new InstanceTransfer(),r=new InstanceReceiver(),heap=new Uint8Array(32);heap.set([1,2,3,4],8);
 const original={world:{instances3d:{a:{asset:'a',count:1,memory:{offset:8,byte_length:4,revision:'1'}}}}};
 const a=r.accept(t.encode(original,heap.buffer));assert.equal(original.world.instances3d.a.memory.offset,8);assert.deepEqual([...new Uint8Array(r.memory(a.world.instances3d.a))],[1,2,3,4]);
 assert.equal(t.encode(original,heap.buffer).updates.length,0);
 original.world.instances3d.a.memory.revision='2';r.accept(t.encode(original,heap.buffer));t.recycle(r.takeRecycled());
 original.world.instances3d.a.memory.revision='3';r.accept(t.encode(original,heap.buffer));assert.equal(t.report().reused_bytes,4);
 r.accept(t.encode({world:{instances3d:{}}},heap.buffer));assert.equal(r.takeRecycled().length,2);
});

test('reload retires buffers absent from the new project',()=>{
 const t=new InstanceTransfer(),r=new InstanceReceiver(),heap=new ArrayBuffer(40);
 const value={world:{instances3d:{old:{asset:'a',count:1,memory:{offset:0,byte_length:40,revision:'1'}}}}};
 r.accept(t.encode(value,heap));t.reset();
 r.accept(t.encode({world:{instances3d:{}}},heap));assert.equal(r.buffers.size,0);assert.equal(r.takeRecycled().length,1);
});

test('entities that are the same frozen object do not cross again, and the page keeps its own of them',()=>{
 const sender=new InstanceTransfer(),receiver=new InstanceReceiver(),heap=new ArrayBuffer(0);
 const one=(id,x)=>Object.freeze({id,transform:Object.freeze({x,y:0})}),loose={id:'loose',transform:{x:0,y:0}};
 const send=entities=>{const source={world:{frame:1,entities}},packet=structuredClone(sender.encode(source,heap));assert.equal(source.world.entities,entities);return {wire:packet.entities,got:receiver.accept(packet).world.entities};};
 const a=one('a',1),b=one('b',2),first=send({a,b,loose});
 assert.deepEqual(Object.keys(first.wire.changed),['a','b','loose']);assert.equal(first.wire.base,undefined);assert.deepEqual(first.got,{a,b,loose});
 loose.transform.x=5;const second=send({a,b:one('b',3),loose});
 assert.deepEqual(Object.keys(second.wire.changed),['b','loose'],'what may have been written to crosses every time');assert.equal(second.wire.ids,undefined);
 assert.equal(second.got.a,first.got.a);assert.equal(second.got.b.transform.x,3);assert.equal(second.got.loose.transform.x,5);assert.equal(first.got.b.transform.x,2);
 // Another order, one gone, one new, and a name that is no ordinary key.
 const odd=Object.defineProperty({c:one('c',4),a},'__proto__',{value:one('__proto__',9),enumerable:true}),third=send(odd);
 assert.deepEqual(third.wire.ids,['c','a','__proto__']);assert.deepEqual(Object.keys(third.got),['c','a','__proto__']);assert.equal(third.got.a,first.got.a);
 assert.equal(Object.getOwnPropertyDescriptor(third.got,'__proto__').value.transform.x,9);
 assert(keepsEntries(third.got)&&Object.isFrozen(third.got));
 const held=receiver.entities,wire={format:'entities-delta-v1',generation:9,base:held.generation,changed:{}};
 assert.throws(()=>receiver.accept({value:{world:{}},entities:{...wire,base:1}}),/TRANSFER_ENTITIES_MISSING/);
 for(const wrong of [{ids:['gone']},{ids:'a'},{changed:null},{format:'other'},{extra:1}])assert.throws(()=>receiver.accept({value:{world:{}},entities:{...wire,...wrong}}),/TRANSFER_ENTITIES_INVALID/);
 assert.equal(receiver.entities,held);
 // A world without entities ends them on both sides; a load starts over.
 receiver.accept(structuredClone(sender.encode({world:{frame:2}},heap)));assert.equal(receiver.entities,null);
 assert.equal(send({a}).wire.base,undefined);sender.reset();assert.equal(send({a}).wire.base,undefined);
});
