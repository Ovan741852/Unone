import {cancelRuntimePrefetch,createRuntimeCore,followRuntimePrefetch,loadRuntime,prefetchedRuntime} from './runtime-core.mjs';
import {InstanceReceiver} from './instance-transfer.mjs';
import {openWorker,scriptToHandOver} from './open-worker.mjs';
import {withSum} from './deferred-data-host.mjs';
const FIRST_ANSWER_MS=10000;
let early=null;
async function open(WorkerClass,signal){
 if(!WorkerClass)throw Error('WORKER_UNAVAILABLE');
 const url=new URL('./runtime-worker.js',import.meta.url);
 const script=await scriptToHandOver(url,{signal});
 if(signal.aborted)throw signal.reason;
 return openWorker(url,WorkerClass,globalThis.origin,script);
}
/** Opens the simulation's Worker ahead, so that its scripts load beside everything else the page waits for. */
export function warmWorker(WorkerClass=globalThis.Worker){
 if(early)return;
 const controller=new AbortController();
 const ahead=early={worker:open(WorkerClass,controller.signal),controller,error:null};
 ahead.worker.then(worker=>{worker.onerror=event=>{ahead.error=Error('WORKER_FAILED: '+event.message);};},()=>{/* asked for in earnest, it says so */});
}
async function takeWorker(WorkerClass,signal){
 const taken=early;early=null;
 if(!taken)return open(WorkerClass,signal);
 const cancel=()=>taken.controller.abort(signal.reason);
 signal.addEventListener('abort',cancel,{once:true});
 try{
  const worker=await taken.worker;
  if(taken.error){worker.terminate();throw taken.error;}
  return worker;
 }finally{signal.removeEventListener('abort',cancel);}
}
/** Whether a Worker can be opened here at all. */
export const picksWorker=(WorkerClass=globalThis.Worker)=>typeof WorkerClass==='function';
/** `auto`, which every game is, runs the simulation beside the page. Only where no Worker opens or answers does the page run it itself. */
export async function createRuntimeBackend({kind='main',...options}){
 if(kind!=='auto')return openBackend({...options,kind});
 if(picksWorker(options.WorkerClass)){
  try{return await openBackend({...options,kind:'worker',firstAnswerMs:FIRST_ANSWER_MS});}
  catch(error){console.warn('RUNTIME_WORKER_UNAVAILABLE',error);}
 }
 return openBackend({...options,kind:'main'});
}
async function openBackend({kind,url,timeoutMs=30000,firstAnswerMs=timeoutMs,jobPolicy={},spatialBackend='cpu',requirePhysicalViewport=true,observationDigest=true,observationKeys=null,device={cores:globalThis.navigator?.hardwareConcurrency,memoryGB:globalThis.navigator?.deviceMemory},WorkerClass=globalThis.Worker,profiler=null,readDeferredSource}){
 if(!['main','worker'].includes(kind))throw Error('RUNTIME_BACKEND_INVALID');
 let closed=false,pending=0,tail=Promise.resolve(),metrics={backend:kind},serial=0,current=null;
 const receiver=new InstanceReceiver();let worker,core,port;
 const reads=new Map();
 function shutdown(error=Error('RUNTIME_CLOSED')){if(closed)return;closed=true;port?.close();for(const read of reads.values())read.abort();reads.clear();worker?.terminate();core?.close();receiver.clear();if(current){clearTimeout(current.timer);current.reject(error);current=null;}}
 function listen(){
  worker.onerror=event=>shutdown(Error('WORKER_FAILED: '+event.message));
  worker.onmessage=({data})=>{
   const arrived=profiler?profiler.now():0;if(!current||data.id!==current.id){shutdown(Error('WORKER_RESPONSE_STALE'));return;}
   const request=current;
   // `after`: the page still draws what the last request brought. This one stays in flight, but it is no longer late.
   if(request.after){const after=request.after;request.after=null;clearTimeout(request.timer);after.then(()=>{if(current===request)admit(data,arrived);});return;}
   admit(data,arrived);
  };
  const admit=(data,arrived)=>{
   const request=current;
   if(!data.ok){current=null;clearTimeout(request.timer);if(request.event)workerSpans(request,data.profile,arrived,arrived);request.reject(Error(data.error));return;}
   // Keep the request and its timeout owned until packet admission succeeds.
   // A rejected resource delta must reject the in-flight request, never leave
   // an unresolvable tick after cancelling its only timeout.
   let value;try{value=data.packets?data.packets.map(packet=>receiver.accept(packet)):receiver.accept(data.packet);if(request.event)workerSpans(request,data.metrics?.profile,arrived,profiler.now());}
   catch(error){shutdown(error);return;}
   metrics=data.metrics??metrics;current=null;clearTimeout(request.timer);request.resolve(value);
  };
 }
 async function initializeWorker(signal){
  const candidate=await takeWorker(WorkerClass,signal);
  if(signal.aborted){candidate.terminate();throw signal.reason;}
  worker=candidate;
  listen();
  const {wasm,script}=await prefetchedRuntime(url);
  if(signal.aborted)throw signal.reason;
  await request({kind:'init',url,...(wasm?{wasm}:{}),...(script?{script}:{}),jobPolicy,device,spatialBackend,requirePhysicalViewport,...(observationDigest?{}:{observationDigest:false}),...(observationKeys===null?{}:{observationKeys}),...(profiler?{profile:true}:{})});
 }
 // The Worker has one deadline from opening the script through its first reply. In a sandbox the script and its
 // prefetched runtime can still be downloading before a command can be sent. It counts from the last piece of the
 // engine that came: a slow line that still brings it is not given up, which would download it all again.
 async function startWorker(){
  const controller=new AbortController();
  const {signal}=controller;
  let timer;
  const timeout=new Promise((_,reject)=>{
   const late=()=>{
    const error=Error('WORKER_STARTUP_TIMEOUT');
    controller.abort(error);
    reject(error);
   };
   const wait=()=>{clearTimeout(timer);timer=setTimeout(late,firstAnswerMs);};
   wait();
   followRuntimePrefetch(url,wait);
  });
  try{await Promise.race([initializeWorker(signal),timeout]);}
  catch(error){shutdown(error);if(signal.aborted)cancelRuntimePrefetch(url);throw error;}
  finally{followRuntimePrefetch(url,null);clearTimeout(timer);}
 }
 async function dispatch(command,event=null,after=null){if(closed)throw Error('RUNTIME_CLOSED');if(core){const at=performance.now();if(event)profiler.span(event,'queue_wait',event.start_ms,at);let value;try{value=await core.execute(command);}finally{if(event)coreSpans(event,at,profiler.now());}metrics={backend:'main',jobs:core.report(),viewport:core.report().viewport,execute_ms:performance.now()-at,visibility_hooks:core.listens(),...core.memory()};return value;}
  return new Promise((resolve,reject)=>{
   const id=++serial,recycled=receiver.takeRecycled();
   const timer=setTimeout(()=>shutdown(Error('WORKER_REQUEST_TIMEOUT')),command.kind==='init'?firstAnswerMs:timeoutMs);
   current={id,resolve,reject,timer,after,...(event?{event,posted:profiler.now()}:{})};
   try{
    let transfer=recycled;
    if(command.kind==='load'&&command.data){
     const buffers=new Set(recycled);
     for(const asset of command.data)buffers.add(asset.bytes.buffer);
     transfer=[...buffers];
    }
    // Deferred data shares the page's picture and sound downloads, even between simulation ticks. The page sums it up as
    // well: in a sandboxed frame it has SHA-256 and its Worker has not.
    if(command.kind==='init'&&readDeferredSource){
     const {port1,port2}=new MessageChannel();port=port1;
     port.onmessage=async({data:{id,source}})=>{
      if(closed)return;
      if(source===undefined){reads.get(id)?.abort();return;}
      const read=new AbortController();reads.set(id,read);
      try{
       const file=await withSum(await readDeferredSource(source,read.signal));
       if(!read.signal.aborted)port.postMessage({id,...file},[file.bytes.buffer]);
      }catch{if(!read.signal.aborted)port.postMessage({id});}
      finally{reads.delete(id);}
     };
     worker.postMessage({id,command,recycled,content:port2},[...transfer,port2]);
    }else worker.postMessage({id,command,recycled},transfer);
   }catch(error){shutdown(error);}
  });
 }
 // Opt-in profiling helpers. Core marks are consecutive, so children of one parent never overlap.
 function traceSpans(event,trace,parent,toHost){
  if(!trace)return;let at=toHost(trace.start_ms);for(const [name,t] of trace.marks){const end=toHost(t);profiler.span(event,name,at,end,parent);at=end;}
  if(trace.observation_bytes!==undefined)profiler.set(event,{observation_bytes:trace.observation_bytes});
  if(trace.world_field_publications!==undefined)profiler.set(event,{world_field_publications:trace.world_field_publications});
  if(trace.marks.some(([name])=>name==='tick_abi_atomic'))profiler.set(event,{tick_abi:'atomic_update_and_serialization_unsplit'});
 }
 function coreSpans(event,at,done){profiler.span(event,'execute',at,done);traceSpans(event,core.trace(),'execute',t=>t);}
 function workerSpans(request,remote,arrived,admitted){
  const {event,posted}=request,span=(n,a,b,p)=>profiler.span(event,n,a,b,p);span('queue_wait',event.start_ms,posted);
  if(!remote){span('worker_round_trip',posted,arrived);span('admission',arrived,admitted);return;}
  const toHost=t=>t+remote.time_origin-profiler.timeOrigin,received=toHost(remote.received_ms),done=toHost(remote.executed_ms??remote.failed_ms);
  span('post_to_worker',posted,received);span('worker_execute',received,done);traceSpans(event,remote.core,'worker_execute',toHost);
  if(remote.packed_ms!==undefined){span('worker_pack',done,toHost(remote.packed_ms));span('worker_to_main',toHost(remote.packed_ms),arrived);}else span('worker_to_main',done,arrived);
  span('admission',arrived,admitted);profiler.set(event,{clock_alignment:'worker performance.timeOrigin'});
 }
 // An idle Worker gets its command before request() returns, so a caller that goes on to draw does not hold it back.
 const enqueue=(command,event,after)=>worker&&pending===1?dispatch(command,event,after):tail.then(()=>dispatch(command,event,after));
 function profiledRequest(command,owner,after){
  const event=profiler.begin('command',{command_kind:String(command?.kind),backend:kind,...(owner?{owner}:{})});
  const rejected=error=>{profiler.end(event,'rejected',{error});return Promise.reject(error);};
  if(closed)return rejected(Error('RUNTIME_CLOSED'));if(pending>=32)return rejected(Error('RUNTIME_QUEUE_FULL'));
  pending++;const result=enqueue(command,event,after);tail=result.catch(()=>{});
  return result.then(value=>{for(const one of Array.isArray(value)?value:[value])profiler.tag(one,event.id);profiler.end(event,'ok');return value;},error=>{profiler.end(event,'error',{error});throw error;}).finally(()=>pending--);
 }
 // `owner` is the caller's profile identity; it is ignored when profiling is disabled. A Worker's answer waits for the
 // promise `after`, so that until then what the last request brought stays as it is, its memory included.
 function request(command,owner,after=null){if(profiler)return profiledRequest(command,owner,after);if(closed)return Promise.reject(Error('RUNTIME_CLOSED'));if(pending>=32)return Promise.reject(Error('RUNTIME_QUEUE_FULL'));pending++;const result=enqueue(command,null,after);tail=result.catch(()=>{});return result.finally(()=>pending--);}
 if(kind==='worker')await startWorker();
 else core=createRuntimeCore(await loadRuntime(url),{url,readDeferredSource,jobPolicy,device,spatialBackend,requirePhysicalViewport,observationDigest,packEntityPoses:true,packParticles:'records',observationKeys,...(profiler?{profile:true}:{})});
 return {kind,request,close:shutdown,report:()=>({...metrics,pending,closed}),memory:batch=>core?core.module.HEAPU8.buffer:receiver.memory(batch)};
}
