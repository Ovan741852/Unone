import {openWorker} from './open-worker.mjs';
// Resource policy is host-only. It must never choose gameplay delivery ticks.
export function chooseJobWorkers(options={},device={}) {
  if(Object.keys(options).some(k=>!['mode','max_workers','memory_budget_mb'].includes(k)))throw Error('JOB_POLICY_UNKNOWN_FIELD');
  const {mode='auto',max_workers=2,memory_budget_mb=128}=options;
  if(!['auto','inline','workers'].includes(mode)||!Number.isInteger(max_workers)||max_workers<0||max_workers>4||!Number.isFinite(memory_budget_mb)||memory_budget_mb<0||memory_budget_mb>1024)throw Error('JOB_POLICY_INVALID');
  const cores=Number.isInteger(device.cores)&&device.cores>0?device.cores:2;
  const heap=Math.max(device.heapBytes??0,32*1024*1024);
  const budget=Math.min(memory_budget_mb*1024*1024,Number.isFinite(device.memoryGB)?device.memoryGB*1024**3/16:64*1024*1024);
  if(device.workerAvailable===false&&mode==='workers')throw Error('JOB_WORKER_UNAVAILABLE');
  const workers=device.workerAvailable===false?0:mode==='inline'?0:Math.min(max_workers,Math.floor(budget/heap),mode==='workers'?4:Math.max(0,cores-2));
  return {workers,reason:mode==='inline'?'explicit_inline':workers===0?'core_or_memory_budget':'bounded_device_budget',cores,heap_bytes_per_worker:heap,memory_budget_bytes:budget,mode};
}

export function jobRequest(module,value) {
  if(typeof module._unone_web_jobs_request!=='function')throw Error('JOB_ABI_UNAVAILABLE: rebuild the player runtime');
  const bytes=new TextEncoder().encode(JSON.stringify(value)),p=module._unone_web_alloc(bytes.length);
  module.HEAPU8.set(bytes,p);const status=module._unone_web_jobs_request(p,bytes.length);
  const result=JSON.parse(new TextDecoder().decode(module.HEAPU8.subarray(module._unone_web_observation_ptr(),module._unone_web_observation_ptr()+module._unone_web_observation_len())));
  if(status!==0)throw Object.assign(Error(JSON.stringify(result)),{code:result?.error});
  return result;
}

export function configureJobWorkers(module,options,device){
  if(typeof module._unone_web_jobs_request!=='function')return {workers:0,reason:'no_job_abi'};
  const policy=chooseJobWorkers(options,device);
  if(policy.workers===0)return policy;
  try{jobRequest(module,{kind:'configure',workers:policy.workers});}
  catch(error){
    // Older cores export the ABI even when the project's jobs switch is off. Some builds omit jobs entirely.
    if(error.code==='JOBS_SYSTEM_DISABLED')return {...policy,workers:0,reason:'jobs_disabled'};
    if(error.code==='JOBS_SYSTEM_NOT_COMPILED')return {...policy,workers:0,reason:'jobs_not_compiled'};
    throw error;
  }
  return policy;
}

// A bounded, lazy pool; a slot owns one independent WASM/Luau executor. No Worker opens before the first job. Until one
// is open, and where none opens, jobs run here: nobody waits for a Worker to start. `engine` is what the host already
// has of the runtime ({wasm,script}), so that a Worker downloads nothing.
export function createJobPool({url,workers:limit,engine={},executeInline,WorkerClass=globalThis.Worker,timeoutMs=30000,now=()=>performance.now()}) {
  if(!Number.isInteger(limit)||limit<0||limit>4)throw Error('JOB_WORKER_COUNT_INVALID');
  let workers=limit,closed=false,serial=0,active=0;
  const slots=[],queue=[],history=new Map(),recent=[];
  function record(value){recent.push(value);if(recent.length>64)recent.shift();}
  const metrics={submitted:0,completed:0,inline_jobs:0,worker_jobs:0,input_bytes:0,output_bytes:0,queue_ms:0,roundtrip_ms:0,execution_ms:0,kernel_errors:0,failures:0};
  function finish(slot,error,result){const task=slot.task;if(!task)return;slot.task=null;clearTimeout(slot.timer);active--;if(error){metrics.failures++;record({job:task.work.id,source_path:task.work.path,backend:"worker",error:String(error)});task.reject(error);}else{metrics.completed++;metrics.output_bytes+=result.output?.byteLength??0;if(result.error)metrics.kernel_errors++;record({job:task.work.id,source_path:task.work.path,backend:"worker",reason:"parallel_kernel",queue_ms:task.dispatched-task.queued,roundtrip_ms:now()-task.dispatched,execution_ms:result.run_ms,executor_profile:result.profile,error:result.error??null});metrics.roundtrip_ms+=now()-task.dispatched;metrics.execution_ms+=result.run_ms;const h=history.get(task.work.source)??{count:0,total:0};h.count++;h.total+=result.run_ms;history.set(task.work.source,h);task.resolve(result);}pump();}
  function fail(error){closed=true;for(const slot of slots){slot.worker.terminate();finish(slot,error);}while(queue.length)queue.shift().reject(error);}
  // A Worker that did not open had no job yet: the others go on with as many as did open, or without any.
  function unopened(slot,error){
    if(closed||!slots.includes(slot))return;
    clearTimeout(slot.timer);slot.worker?.terminate();slots.splice(slots.indexOf(slot),1);workers=slots.length;
    console.warn('JOB_WORKER_UNAVAILABLE: '+(error?.message??error));pump();
  }
  function makeSlot(){
    const slot={worker:null,ready:false,task:null,timer:null};slots.push(slot);
    let worker;try{worker=slot.worker=openWorker(new URL('./job-worker.js',import.meta.url),WorkerClass);}catch(error){unopened(slot,error);return;}
    slot.timer=setTimeout(()=>unopened(slot,'no answer'),timeoutMs);
    worker.onerror=e=>slot.ready?fail(Error('JOB_WORKER_FAILED: '+e.message)):unopened(slot,e.message);
    worker.onmessage=({data})=>{
      if(!slot.ready){if(data.kind==='ready'){clearTimeout(slot.timer);slot.ready=true;pump();}else unopened(slot,data.error);return;}
      if(!slot.task||data.id!==slot.task.id){fail(Error('JOB_WORKER_RESPONSE_INVALID'));return;}
      if(!data.ok){fail(Error(data.error??'JOB_WORKER_FAILED'));return;}
      if(data.result?.id!==slot.task.work.id||!Number.isFinite(data.result.run_ms)||data.result.run_ms<0){fail(Error('JOB_WORKER_RESPONSE_INVALID'));return;}
      if((data.result.error===null&&(!(data.result.output instanceof ArrayBuffer)||data.result.output.byteLength>262144))||(data.result.error!==null&&(typeof data.result.error!=='string'||data.result.output!==null))){fail(Error('JOB_WORKER_RESPONSE_INVALID'));return;}
      slot.transport=data.transport??null;finish(slot,null,data.result);
    };
    worker.postMessage({kind:'init',url,...engine});
  }
  function inline(work,reason){
    metrics.inline_jobs++;try{const result=executeInline(work);metrics.output_bytes+=result.output?.byteLength??0;if(result.error)metrics.kernel_errors++;record({job:work.id,source_path:work.path,backend:"inline",reason,execution_ms:result.run_ms,executor_profile:result.profile,error:result.error??null});metrics.completed++;metrics.execution_ms+=result.run_ms;return Promise.resolve(result);}catch(e){metrics.failures++;return Promise.reject(e);}
  }
  function pump(){if(closed)return;while(queue.length){let slot=slots.find(s=>s.ready&&!s.task);if(!slot){if(slots.length<workers)makeSlot();return;}const task=queue.shift();slot.task=task;active++;task.dispatched=now();metrics.queue_ms+=task.dispatched-task.queued;metrics.worker_jobs++;slot.timer=setTimeout(()=>fail(Error('JOB_WORKER_TIMEOUT')),timeoutMs);try{slot.worker.postMessage({kind:'execute',id:task.id,work:task.work},[task.work.input]);}catch(e){fail(e);return;}}}
  return {
    submit(work){
      if(closed)return Promise.reject(Error('JOB_POOL_CLOSED'));
      if(queue.length+active>=16)return Promise.reject(Error('JOB_QUEUE_FULL'));
      if(!(work.input instanceof ArrayBuffer)||work.input.byteLength>262144)return Promise.reject(Error('JOB_BINARY_BUFFER_REQUIRED'));
      metrics.submitted++;metrics.input_bytes+=work.input.byteLength;const h=history.get(work.source);
      // Four measured samples before selecting inline for a small kernel.
      if(h&&h.count>=4&&h.total/h.count<0.25)return inline(work,'measured_small_kernel');
      if(workers>0&&!slots.length)makeSlot();
      if(!slots.some(slot=>slot.ready))return inline(work,workers===0?'no_workers':'workers_starting');
      return new Promise((resolve,reject)=>{queue.push({id:++serial,work,resolve,reject,queued:now()});pump();});
    },
    close(){fail(Error('JOB_POOL_CLOSED'));},
    report(){return {...metrics,recent:[...recent],worker_limit:limit,workers_started:slots.length,active,queued:queue.length,closed,transport:'UJB1 binary payloads + transferable ArrayBuffer',worker_transport:slots.map(s=>s.transport??null),timing_scope:'host-local, excluded from canonical state'};}
  };
}
