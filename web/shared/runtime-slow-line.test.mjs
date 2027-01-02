import test from 'node:test';
import assert from 'node:assert/strict';
import {createRuntimeBackend} from './runtime-backend.mjs';
import {prefetchRuntime} from './runtime-core.mjs';

const url='https://player.invalid/runtime/unone-player.js';
const nextTurn=()=>new Promise(setImmediate);

// The one that stops comes first: a page keeps the engine it has compiled, for good.
test('an engine that stops coming is given up, and one that comes slowly but steadily is waited for',async t=>{
 t.mock.timers.enable({apis:['setTimeout']});
 for(const stops of [true,false]){
  let worker,line,fetchSignal;
  class Recorded{
   sent=[];ended=0;
   constructor(){worker=this;}
   postMessage({command}){this.sent.push(command);}
   terminate(){this.ended++;}
  }
  prefetchRuntime(url,{
   fetchImpl:async(_url,{signal})=>{fetchSignal=signal;return new Response(new ReadableStream({start(controller){line=controller;}}));},
   compileStreaming:async response=>{await (await response).arrayBuffer();return 'compiled module';},
   doc:null,
  });
  const started=createRuntimeBackend({kind:'worker',url,timeoutMs:20,WorkerClass:Recorded});
  const timedOut=assert.rejects(started,/WORKER_STARTUP_TIMEOUT/);
  await nextTurn();
  for(let piece=0;piece<5;piece++){t.mock.timers.tick(15);line.enqueue(new Uint8Array(1000));await nextTurn();}
  assert.equal(fetchSignal.aborted,false);
  assert.equal(worker.ended,0);
  if(!stops){
   line.close();await nextTurn();await nextTurn();
   assert.deepEqual(worker.sent.map(({kind,wasm})=>[kind,wasm]),[['init','compiled module']]);
  }
  t.mock.timers.tick(20);
  await timedOut;
  assert.equal(worker.ended,1);
  assert.equal(worker.sent.length,stops?0:1);
  assert(fetchSignal.aborted);
 }
});
