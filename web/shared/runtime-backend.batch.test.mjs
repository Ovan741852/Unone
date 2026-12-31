// Several due ticks as one Worker command, over the real backend and Worker script with a fake WASM ABI.
import test from 'node:test';
import assert from 'node:assert/strict';
import fs from 'node:fs';
import vm from 'node:vm';
import {pathToFileURL} from 'node:url';
import {resolve} from 'node:path';
const exported=process.env.UNONE_JOINED_EXPORT,shared=exported?pathToFileURL(resolve(exported,'web/shared')+'/'):import.meta.url;
const {createRuntimeBackend}=await import(new URL(exported?'./common.js':'./runtime-backend.mjs',shared));
const workerURL=new URL('./runtime-worker.js',shared),workerSource=fs.readFileSync(workerURL,'utf8');
const heap=new Uint8Array(1<<20),OBSERVATION=65536,abi={frame:0,presenting:[],length:0};
function publish(value){const bytes=new TextEncoder().encode(JSON.stringify(value));heap.set(bytes,OBSERVATION);abi.length=bytes.length;return 0;}
const world=()=>({world:{frame:abi.frame,instances3d:{}}});
const runtime={HEAPU8:heap,_unone_web_alloc:()=>0,_unone_web_observation_ptr:()=>OBSERVATION,_unone_web_observation_len:()=>abi.length,
 _unone_web_load_project:()=>{abi.frame=0;return publish(world());},_unone_web_set_instance_transport:()=>publish(world()),
 _unone_web_set_input_frame:()=>0,_unone_web_set_presenting:value=>{abi.presenting.push(value);},_unone_web_tick:()=>{abi.frame++;return publish(world());}};
class VmWorker{
 static last=null;
 constructor(){
  VmWorker.last=this;this.sent=[];const channels=this.channels=[];
  this.context=vm.createContext({URL,performance,MessageChannel:class{constructor(){const channel=new MessageChannel();channels.push(channel);return channel;}},location:{origin:'http://unone.test'},importScripts(){Object.assign(globalThis.Module,runtime);globalThis.Module.onRuntimeInitialized();},
   postMessage:(data,transfer)=>{const sent=structuredClone(data,{transfer:transfer??[]});setTimeout(()=>this.onmessage?.({data:sent}));}});
  new vm.Script(workerSource,{filename:workerURL.href,importModuleDynamically:vm.constants.USE_MAIN_CONTEXT_DEFAULT_LOADER}).runInContext(this.context);
 }
 postMessage(message){this.sent.push(message);setTimeout(()=>this.context.onmessage({data:structuredClone(message)}));}
 terminate(){for(const channel of this.channels)channel.port1.close();}
}
test('a batch publishes every tick and only its last one presents; an idle Worker gets its command at once',async()=>{
 const backend=await createRuntimeBackend({kind:'worker',url:'http://unone.test/runtime/unone-player.js',WorkerClass:VmWorker});
 await backend.request({kind:'load',payload:{config:{}},seed:'42'});
 const sent=VmWorker.last.sent.length,input={actions:[]};
 const flight=backend.request({kind:'ticks',ticks:[{input,presenting:false},{input,presenting:false},{input,presenting:true}]});
 assert.equal(VmWorker.last.sent.length,sent+1,'posted before request() returns');
 const queued=backend.request({kind:'tick',input,presenting:true});
 assert.equal(VmWorker.last.sent.length,sent+1,'one command in flight; the next waits its turn');
 const published=await flight;
 assert.deepEqual(published.map(value=>value.world.frame),[1,2,3]);assert.equal((await queued).world.frame,4);
 assert.deepEqual(abi.presenting,[0,0,1,1]);assert.equal(backend.report().pending,0);
 await assert.rejects(backend.request({kind:'ticks',ticks:[]}),/RUNTIME_COMMAND_INVALID/);
 backend.close();
});
test('between commands the Worker collects garbage a little at a time, and a command that comes is next',async()=>{
 const module=globalThis.Module,order=[],plain=module._unone_web_tick;let left=0; // the realm's one runtime
 module._unone_web_collect_a_little=()=>{if(left===0)return 0;left--;order.push('part');return 1;};
 module._unone_web_tick=()=>{order.push('tick');return plain();};
 try{
  const backend=await createRuntimeBackend({kind:'worker',url:'http://unone.test/runtime/unone-player.js',WorkerClass:VmWorker});
  await backend.request({kind:'load',payload:{config:{}},seed:'42'});
  const input={actions:[]};left=1e6;
  await backend.request({kind:'tick',input,presenting:true});await backend.request({kind:'tick',input,presenting:true});
  const second=order.lastIndexOf('tick');
  assert.ok(second>16&&left>0,'the second tick came in the middle of a collection');assert.equal((second-1)%16,0,'and waited for no more than one share of it');
  left=40;await new Promise(resolve=>setTimeout(resolve,60));
  assert.equal(left,0,'nobody asks: it goes on to the end');const done=order.length;await new Promise(resolve=>setTimeout(resolve,30));assert.equal(order.length,done);
  backend.close();
 }finally{delete module._unone_web_collect_a_little;module._unone_web_tick=plain;}
});
test('an answer waits for `after`: until then the last one stays current and nothing overtakes it',async()=>{
 const backend=await createRuntimeBackend({kind:'worker',url:'http://unone.test/runtime/unone-player.js',WorkerClass:VmWorker,timeoutMs:60});
 await backend.request({kind:'load',payload:{config:{}},seed:'42'});
 const input={actions:[]},order=[];let draw;const drawn=new Promise(resolve=>{draw=resolve;});
 const held=backend.request({kind:'tick',input,presenting:true},undefined,drawn).then(value=>{order.push('held');return value;});
 const next=backend.request({kind:'tick',input,presenting:true}).then(value=>{order.push('next');return value;});
 await new Promise(resolve=>setTimeout(resolve,120));
 assert.deepEqual(order,[],'an answer that has come cannot time out');assert.equal(backend.report().pending,2);
 draw();assert.deepEqual([(await held).world.frame,(await next).world.frame],[1,2]);assert.deepEqual(order,['held','next']);backend.close();
});
test('a safe area that changes while particles live does not send their buffer a second time',async()=>{
 const ROWS=OBSERVATION/2,values=[0,1, 1,2,3, .5, 1,1,1,1, 0,0, ...Array(11).fill(NaN)],set=[],module=globalThis.Module,plain=module._unone_web_tick; // the realm's one runtime
 module._unone_web_set_particle_transport=()=>0;module._unone_web_set_observation_digest=()=>0;
 module._unone_web_set_viewport_safe_area=(...inset)=>{set.push(inset);return 0;};
 module._unone_web_tick=()=>{abi.frame++;new Float64Array(heap.buffer,ROWS,values.length).set(values);
  return publish({world:{frame:abi.frame,instances3d:{},particles:[]},particle_rows:{format:'particle-rows-memory-v1',count:1,rows:{offset:ROWS,byte_length:values.length*8},
   styles:[{id:'p/spark',instance:'p',emitter:'spark',sprite_shape:'streak',additive:true}]}});};
 try{
  const backend=await createRuntimeBackend({kind:'worker',url:'http://unone.test/runtime/unone-player.js',WorkerClass:VmWorker,observationDigest:false});
  await backend.request({kind:'load',payload:{config:{}},seed:'42'});
  for(let i=0;i<3;i++){
   const {world}=await backend.request({kind:'tick',input:{actions:[]},presenting:true});assert.equal(world.particles.length,1);
   assert.equal(await backend.request({kind:'safeArea',value:[i,0,0,1]}),null,'the page keeps the observation it has');
  }
  assert.equal(set.length,3);backend.close();
 }finally{module._unone_web_tick=plain;for(const name of ['_unone_web_set_particle_transport','_unone_web_set_observation_digest','_unone_web_set_viewport_safe_area'])delete module[name];}
});
