import test from 'node:test';
import assert from 'node:assert/strict';
import {createRuntimeBackend,warmWorker} from './runtime-backend.mjs';
import {prefetchRuntime} from './runtime-core.mjs';

const url='https://player.invalid/runtime/unone-player.js';
const nextTurn=()=>new Promise(setImmediate);

class Recorded{
 constructor(){this.sent=[];Recorded.workers.push(this);}
 postMessage(message){this.sent.push(message);}
 terminate(){this.terminations=(this.terminations??0)+1;}
}
Recorded.workers=[];

test('the startup deadline retires the Worker and stale prefetch before any init message',async t=>{
 t.mock.timers.enable({apis:['setTimeout']});
 let resumeCompile,fetchSignal;
 prefetchRuntime(url,{
  fetchImpl:(_url,{signal})=>{fetchSignal=signal;},
  compileStreaming:()=>new Promise(resolve=>{resumeCompile=resolve;}),
  doc:null,
 });
 const started=createRuntimeBackend({kind:'worker',url,timeoutMs:20,WorkerClass:Recorded});
 const timedOut=assert.rejects(started,/WORKER_STARTUP_TIMEOUT/);
 await nextTurn();
 const worker=Recorded.workers.at(-1);
 assert(worker);
 assert.deepEqual(worker.sent,[]);
 t.mock.timers.tick(20);
 await timedOut;
 assert.equal(worker.terminations,1);
 assert(fetchSignal.aborted);
 resumeCompile('late module');
 await nextTurn();
 assert.deepEqual(worker.sent,[]);
});

test('an unanswered init consumes the same deadline, then closes the Worker once',async t=>{
 t.mock.timers.enable({apis:['setTimeout']});
 let resumeCompile;
 prefetchRuntime(url,{fetchImpl:()=>{},compileStreaming:()=>new Promise(resolve=>{resumeCompile=resolve;}),doc:null});
 const started=createRuntimeBackend({kind:'worker',url,timeoutMs:20,WorkerClass:Recorded});
 const timedOut=assert.rejects(started,/WORKER_STARTUP_TIMEOUT/);
 await nextTurn();
 const worker=Recorded.workers.at(-1);
 assert.deepEqual(worker.sent,[]);
 t.mock.timers.tick(12);
 resumeCompile('compiled module');
 await nextTurn();
 assert.deepEqual(worker.sent.map(({command})=>command.kind),['init']);
 t.mock.timers.tick(7);
 assert.equal(worker.terminations,undefined);
 t.mock.timers.tick(1);
 await timedOut;
 assert.equal(worker.terminations,1);
});

test('a stalled sandbox script from warm startup releases auto to main and cannot open a late Worker',async t=>{
 t.mock.timers.enable({apis:['setTimeout']});
 t.mock.method(console,'warn',()=>{});
 const previous={origin:globalThis.origin,fetch:globalThis.fetch,document:globalThis.document,Module:globalThis.Module};
 t.after(()=>Object.assign(globalThis,previous));
 let finishFetch,fetchSignal,mainStarts=0;
 globalThis.origin='null';
 globalThis.fetch=(request,{signal})=>{
  assert.match(request,/runtime-worker\.js$/);
  fetchSignal=signal;
  return new Promise(resolve=>{finishFetch=resolve;});
 };
 globalThis.document={
  createElement:()=>({}),
  head:{append(){mainStarts++;globalThis.Module.HEAPU8=new Uint8Array(8);globalThis.Module.onRuntimeInitialized();}},
 };
 const previousWorkers=Recorded.workers.length;
 warmWorker(Recorded);
 const started=createRuntimeBackend({kind:'auto',url,WorkerClass:Recorded});
 t.mock.timers.tick(9999);
 assert.equal(mainStarts,0);
 assert.equal(fetchSignal.aborted,false);
 t.mock.timers.tick(1);
 const backend=await started;
 t.after(()=>backend.close());
 assert.equal(backend.kind,'main');
 assert.equal(mainStarts,1);
 assert.equal(console.warn.mock.callCount(),1);
 assert(fetchSignal.aborted);
 finishFetch({ok:true,text:async()=>''});
 await nextTurn();
 assert.equal(Recorded.workers.length,previousWorkers);
});
