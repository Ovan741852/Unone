import test from 'node:test';
import assert from 'node:assert/strict';
import {chooseJobWorkers,createJobPool} from './job-pool.mjs';
test('device policy caps resources, supports inline, and rejects typos',()=>{
 assert.equal(chooseJobWorkers({}, {cores:1,memoryGB:8}).workers,0);
 assert.equal(chooseJobWorkers({}, {cores:16,memoryGB:8}).workers,2);
 assert.equal(chooseJobWorkers({max_workers:4},{cores:16,memoryGB:1}).workers,2);
 assert.equal(chooseJobWorkers({}, {cores:16,heapBytes:256*1024**2}).workers,0);
 assert.equal(chooseJobWorkers({mode:'inline'}, {cores:32}).workers,0);
 assert.equal(chooseJobWorkers({}, {cores:16,workerAvailable:false}).workers,0);
 assert.throws(()=>chooseJobWorkers({typo:2}));assert.throws(()=>chooseJobWorkers({max_workers:5}));
});
class FakeWorker {
 static created=[];
 constructor(){FakeWorker.created.push(this);}
 postMessage(data,transfer){if(data.kind==='init'){this.init=data;queueMicrotask(()=>this.onmessage({data:{kind:'ready'}}));}else{assert.deepEqual(transfer,[data.work.input]);this.message=structuredClone(data,{transfer});}}
 complete(){const m=this.message;this.message=null;this.onmessage({data:{id:m.id,ok:true,result:{kind:'complete',id:m.work.id,run_ms:1,output:new Uint8Array([1]).buffer,error:null}}});}
 terminate(){this.terminated=true;}
}
const job=(id,source='copy')=>({id:String(id),source,input:new Uint8Array([1]).buffer}),settled=()=>new Promise(resolve=>setImmediate(resolve));
const executeInline=work=>({kind:'complete',id:work.id,run_ms:1,output:new Uint8Array([1]).buffer,error:null});
async function opened(options){FakeWorker.created=[];const p=createJobPool({url:'http://example.test/a.js',workers:2,WorkerClass:FakeWorker,executeInline,...options});await p.submit(job('first'));await settled();return p;}
test('no Worker before the first job; until one is open jobs run here',async()=>{
 FakeWorker.created=[];const engine={wasm:'compiled',script:'text'},p=createJobPool({url:'http://example.test/a.js',workers:2,WorkerClass:FakeWorker,executeInline,engine});
 assert.equal(FakeWorker.created.length,0);assert.equal((await p.submit(job(1))).id,'1');
 assert.deepEqual([p.report().inline_jobs,p.report().recent[0].reason,FakeWorker.created.length],[1,'workers_starting',1]);
 assert.deepEqual(FakeWorker.created[0].init,{kind:'init',url:'http://example.test/a.js',...engine},'the Worker gets the runtime the page has');
 await settled();const second=p.submit(job(2));FakeWorker.created[0].complete();assert.equal((await second).id,'2');assert.equal(p.report().worker_jobs,1);p.close();
});
test('where no Worker opens, every job runs here and nothing fails',async()=>{
 const warned=[],warn=console.warn;console.warn=text=>warned.push(text);
 try{
  for(const WorkerClass of [class{constructor(){throw Error('refused');}},class{postMessage(){queueMicrotask(()=>this.onerror({message:'blocked'}));}terminate(){}},class{postMessage(){queueMicrotask(()=>this.onmessage({data:{ok:false,error:'no runtime'}}));}terminate(){}}]){
   const p=createJobPool({url:'http://example.test/a.js',workers:2,WorkerClass,executeInline});
   await p.submit(job(1));await settled();assert.equal((await p.submit(job(2))).id,'2');
   const {inline_jobs,worker_jobs,failures,recent,closed}=p.report();assert.deepEqual([inline_jobs,worker_jobs,failures,recent.at(-1).reason,closed],[2,0,0,'no_workers',false]);p.close();
  }
 }finally{console.warn=warn;}
 assert.equal(warned.length,3);assert.match(warned[0],/JOB_WORKER_UNAVAILABLE: refused/);
});
test('a second Worker that does not open leaves the first one all the work',async()=>{
 const warn=console.warn;console.warn=()=>{};
 try{
  class Half extends FakeWorker{postMessage(data,transfer){if(data.kind==='init'&&FakeWorker.created.length===2)queueMicrotask(()=>this.onerror({message:'no room'}));else super.postMessage(data,transfer);}}
  const p=await opened({WorkerClass:Half}),jobs=[p.submit(job(1)),p.submit(job(2))];await settled();
  FakeWorker.created[0].complete();FakeWorker.created[0].complete();
  assert.deepEqual((await Promise.all(jobs)).map(r=>r.id),['1','2']);assert.equal(p.report().workers_started,1);p.close();
 }finally{console.warn=warn;}
});
test('two slots run concurrently; queue stays bounded and closes cleanly',async()=>{
 const p=await opened();
 const jobs=Array.from({length:16},(_,i)=>p.submit({id:String(i),source:'copy',input:new Uint8Array([1]).buffer}));
 await assert.rejects(p.submit({id:'overflow'}),/JOB_QUEUE_FULL/);
 await new Promise(resolve=>setImmediate(resolve));assert.equal(p.report().active,2);assert.equal(FakeWorker.created.length,2);
 // Deliberately complete the second slot first.
 FakeWorker.created[1].complete();FakeWorker.created[0].complete();
 for(let i=2;i<16;i++)FakeWorker.created.find(w=>w.message&&p.report().active).complete();
 const results=await Promise.all(jobs);assert.deepEqual(results.map(r=>r.id),Array.from({length:16},(_,i)=>String(i)));
 p.close();assert.ok(FakeWorker.created.every(w=>w.terminated));
});
test('shutdown rejects active and queued jobs; no orphan promises',async()=>{
 const p=await opened({workers:1});
 const results=Promise.allSettled([p.submit({id:'a',source:'a',input:new ArrayBuffer(0)}),p.submit({id:'b',source:'a',input:new ArrayBuffer(0)})]);
 await new Promise(resolve=>setImmediate(resolve));p.close();assert.ok((await results).every(r=>r.status==='rejected'));
});
