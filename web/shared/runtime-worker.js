// Classic Worker: Emscripten's shipped web glue is loaded without a second VM on main.
let core,transfer,packetBuffers,failed=false,profile=false;
// A page of an opaque origin opens this script through one of its own (open-worker.mjs), which leaves its address here.
const beside=name=>globalThis.unoneScript?import(new URL(name,unoneScript).href):import(name);
const home=()=>globalThis.unoneScript?new URL(unoneScript).origin:location.origin;
// Read at once: the page opens the Worker well before it has something for it to do.
const modules=Promise.all([beside('./runtime-core.mjs'),beside('./instance-transfer.mjs')]);modules.catch(()=>{});
// Runs the runtime's script: its `text` where the page handed it over, else what lies at its address.
const reader=text=>url=>{const own=text&&URL.createObjectURL(new Blob([text],{type:'text/javascript'}));importScripts(own||url);if(own)URL.revokeObjectURL(own);};
const MAX_TICKS=32;
// Between two commands the scripts' garbage is collected, so that a tick need not. A little at a time, each in a task of its
// own: a command that comes meanwhile is next.
let commands=0,rest=null,resting=false;
function collect(){
 if(resting||commands||failed||!core?.collect())return;
 if(!rest){rest=new MessageChannel();rest.port1.onmessage=()=>{resting=false;collect();};}
 resting=true;rest.port2.postMessage(0);
}
// Commands that only set something. The Core answers them with the observation of the last tick, which the page has, and whose
// buffers (live particles) went to it: they cannot be transferred twice, so the page gets none.
const SETS=new Set(['safeArea','aspect']);
// Opt-in profiling (init profile:true): worker-clock span boundaries plus performance.timeOrigin.
const profiled=extra=>profile?{profile:{time_origin:performance.timeOrigin,...extra,core:core?.trace()??null}}:{};
function pageReader(port){
 const reads=new Map();let serial=0;
 port.onmessage=({data:{id,...file}})=>reads.get(id)?.(file);
 return (source,signal)=>new Promise((resolve,reject)=>{
  const id=++serial;
  const abort=()=>{port.postMessage({id});finish({});};
  function finish(file){
   reads.delete(id);signal.removeEventListener('abort',abort);
   if(file.bytes)resolve(file);else reject(Error('CONTENT_LOAD_FAILED'));
  }
  reads.set(id,finish);signal.addEventListener('abort',abort,{once:true});port.postMessage({id,source});
 });
}
onmessage=async({data})=>{
 const {id,command,recycled=[]}=data??{};const received=profile?performance.now():0;
 commands++;
 try{
  if(!Number.isSafeInteger(id)||id<1||failed)throw Error('WORKER_SESSION_INVALID');
  if(!core){if(command?.kind!=='init'||Object.keys(command).some(k=>!['kind','url','jobPolicy','device','spatialBackend','requirePhysicalViewport','observationDigest','observationKeys','profile','wasm','script'].includes(k))||![undefined,true].includes(command.profile))throw Error('WORKER_INIT_REQUIRED');profile=command.profile===true;const [{createRuntimeCore,loadRuntime},{InstanceTransfer,...packets}]=await modules;const url=new URL(command.url);if(url.origin!==home())throw Error('WORKER_RUNTIME_ORIGIN_INVALID');core=createRuntimeCore(await loadRuntime(url.href,reader(command.script),command.wasm),{url:url.href,readDeferredSource:data.content?pageReader(data.content):undefined,jobPolicy:command.jobPolicy,engine:{...(command.wasm?{wasm:command.wasm}:{}),...(command.script?{script:command.script}:{})},device:command.device,spatialBackend:command.spatialBackend,requirePhysicalViewport:command.requirePhysicalViewport,observationDigest:command.observationDigest!==false,packEntityPoses:true,packParticles:'rows',observationKeys:command.observationKeys??null,profile});transfer=new InstanceTransfer();packetBuffers=packets.packetBuffers;postMessage({id,ok:true,packet:{value:null,updates:[],removed:[]}});return;}
  transfer.recycle(recycled);if(command.kind==='load')transfer.reset();
  // `ticks` runs several due ticks as one command, each with its own packet: what a tick publishes once (audio, saves)
  // is never lost to the next. Its executor marks are the last tick's.
  const batch=command.kind==='ticks';if(batch&&(!Array.isArray(command.ticks)||command.ticks.length<1||command.ticks.length>MAX_TICKS||Object.keys(command).length!==2))throw Error('RUNTIME_COMMAND_INVALID');
  const at=performance.now(),packets=[];let pack=0,packed=at;
  for(const one of batch?command.ticks:[command]){const value=await core.execute(batch?{...one,kind:'tick'}:one),done=performance.now();packets.push(transfer.encode(SETS.has(one.kind)?null:value,core.module.HEAPU8.buffer));packed=performance.now();pack+=packed-done;}
  const executed=packed-pack;
  postMessage({id,ok:true,...(batch?{packets}:{packet:packets[0]}),metrics:{backend:'worker',jobs:core.report(),viewport:core.report().viewport,execute_ms:executed-at,pack_ms:pack,visibility_hooks:core.listens(),...core.memory(),transfer:transfer.report(),...profiled({received_ms:received,executed_ms:executed,packed_ms:packed})}},packets.flatMap(packetBuffers));
 }catch(error){postMessage({id,ok:false,error:String(error.message??error),...profiled({received_ms:received,failed_ms:profile?performance.now():0})});}
 finally{commands--;collect();}
};
