// A pack is a one-way stream. Only a file nobody has asked for yet stays here.
const types={png:'image/png',jpg:'image/jpeg',jpeg:'image/jpeg',webp:'image/webp',ktx2:'image/ktx2',svg:'image/svg+xml',
 wav:'audio/wav',mp3:'audio/mpeg',ogg:'audio/ogg',flac:'audio/flac',json:'application/json'};
const cancelled=()=>new DOMException('Aborted','AbortError');
function response({type},bytes){
 return new Response(new ReadableStream({start(c){c.enqueue(bytes);c.close();}}),{headers:{'Content-Type':type,'Content-Length':String(bytes.length)}});
}
export function createContentPacks({index,baseURI,fetchImpl=globalThis.fetch,early={},assets=[],maxBytes=32<<20}={}){
 const files=new Map(),started=new Set(),stopper=new AbortController(),signals=new WeakMap();
 const stats={packs_loaded:0,files_from_packs:0,files_alone:0,bytes_unclaimed:0};
 const address=path=>new URL('content/'+path,baseURI).href;
 if(index&&index.version!==1)throw Error('CONTENT_PACK_INDEX_INVALID');
 for(const row of index?.packs??[]){
  if(!/^packs\/[a-z0-9_-]+\.bin$/i.test(row.path))throw Error('CONTENT_PACK_INDEX_INVALID');
  const pack={path:row.path,later:row.later,files:[],low:false,reader:null};
  let offset=0;
  for(const [path,at,length] of row.files){
   if(at!==offset||!Number.isSafeInteger(length)||length<0)throw Error('CONTENT_PACK_INDEX_INVALID');
   offset+=length;
   const type=types[path.split('.').pop().toLowerCase()]??'application/octet-stream';
   const file={pack,type,length,waiting:new Set(),kept:null,spent:false};
   pack.files.push(file);files.set(address(path),file);
  }
  if(offset!==row.bytes)throw Error('CONTENT_PACK_INDEX_INVALID');
 }
 for(const asset of assets)if(asset.encoding?.mime&&(asset.kind==='audio'||asset.kind==='texture2d')){
  const file=files.get(address(asset.source));if(file)file.type=asset.encoding.mime;
 }
 function drop(file){
  if(file.kept){stats.bytes_unclaimed-=file.length;file.kept=null;}
  file.spent=true;
 }
 function arrive(file,bytes){
  if(file.spent)return;
  if(file.waiting.size){
   drop(file);
   for(const ask of file.waiting){stats.files_from_packs++;ask.end(response(file,bytes));}
   return;
  }
  file.kept=bytes;stats.bytes_unclaimed+=bytes.length;
  if(stats.bytes_unclaimed>maxBytes)for(const pack of started){
   for(const other of pack.files)if(other.kept)drop(other);
   if(stats.bytes_unclaimed<=maxBytes)break;
  }
 }
 async function read(pack,priority){
  started.add(pack);pack.low=priority==='low';
  const path='content/'+pack.path,first=early[path];delete early[path];
  try{
   const r=await (first??fetchImpl(new URL(path,baseURI),{priority,signal:stopper.signal}));
   if(r.status!==200||stopper.signal.aborted){r.body?.cancel().catch(()=>{});throw Error('CONTENT_PACK_FAILED');}
   const reader=pack.reader=r.body.getReader();
   let chunk=null,pos=0;
   for(const file of pack.files){
    const bytes=file.spent?null:new Uint8Array(file.length);
    for(let at=0;at<file.length;){
     if(!chunk||pos===chunk.length){
      const {done,value}=await reader.read();
      if(done||stopper.signal.aborted)throw Error('CONTENT_PACK_SHORT');
      chunk=value;pos=0;
     }
     const n=Math.min(chunk.length-pos,file.length-at);
     bytes?.set(chunk.subarray(pos,pos+n),at);pos+=n;at+=n;
    }
    arrive(file,bytes);
   }
   stats.packs_loaded++;
  }catch{
   for(const file of pack.files)if(!file.kept&&!file.spent){
    drop(file);
    for(const ask of file.waiting)ask.fallback();
   }
  }finally{
   pack.reader?.cancel().catch(()=>{});pack.reader=null;
  }
 }
 async function alone(url,options){
  stats.files_alone++;
  const {signal}=options;
  if(!signal)return fetchImpl(url,{...options,signal:stopper.signal});
  if(AbortSignal.any)return fetchImpl(url,{...options,signal:AbortSignal.any([signal,stopper.signal])});
  // Older browsers need the link through the body read too. Pictures share one signal.
  if(!signals.has(signal)){
   const controller=new AbortController(),abort=()=>controller.abort();
   stopper.signal.addEventListener('abort',abort,{once:true});
   signal.addEventListener('abort',()=>{stopper.signal.removeEventListener('abort',abort);abort();},{once:true});
   signals.set(signal,controller.signal);
  }
  return fetchImpl(url,{...options,signal:signals.get(signal)});
 }
 // The owner may already be awaiting a low-priority download when play catches up.
 function urgent(url){
  const file=files.get(new URL(url,baseURI).href);
  if(file?.pack.low)file.waiting.values().next().value?.hurry();
 }
 async function fetchFile(url,options={}){
  const {priority,signal}=options;
  if(stopper.signal.aborted||signal?.aborted)throw cancelled();
  const file=files.size&&files.get(new URL(url,baseURI).href);
  if(!file||file.spent)return alone(url,options);
  const {pack}=file;
  if(file.kept){
   const bytes=file.kept;drop(file);stats.files_from_packs++;return response(file,bytes);
  }
  if(!started.has(pack)&&pack.later&&priority==='high'){drop(file);return alone(url,options);}
  return new Promise((resolve,reject)=>{
   const abort=()=>end(null,cancelled());
   function end(result,error){
    if(!file.waiting.delete(ask))return;
    signal?.removeEventListener('abort',abort);
    if(!file.waiting.size){
     clearTimeout(file.timer);file.timer=null;
     file.controller?.abort();file.controller=file.race=null;
    }
    if(error)reject(error);else resolve(result);
   }
   function fallback(){
    clearTimeout(file.timer);
    if(file.race)file.race.then(({bytes,error})=>end(bytes?response(file,bytes):error.clone()),e=>end(null,e));
    else alone(url,options).then(r=>end(r),e=>end(null,e));
   }
   function hurry(){
    if(file.timer!=null)return;
    file.timer=setTimeout(()=>{
     const controller=file.controller=new AbortController();
     // Headers alone haven't beaten the stream. A failed shortcut still leaves the pack a chance.
     file.race=alone(url,{...options,signal:controller.signal,priority:'high'}).then(async r=>r.ok?{bytes:new Uint8Array(await r.arrayBuffer())}:{error:r});
     file.race.then(({bytes})=>{
      if(!bytes||controller.signal.aborted)return;
      drop(file);
      for(const waiter of file.waiting)waiter.end(response(file,bytes));
     },()=>{});
    },3000);
   }
   const ask={end,abort,hurry,fallback};
   file.waiting.add(ask);signal?.addEventListener('abort',abort,{once:true});
   if(!started.has(pack))read(pack,priority);
   if(pack.low&&priority!=='low')hurry();
  });
 }
 function stop(){
  stopper.abort();
  for(const pack of started){
   pack.reader?.cancel().catch(()=>{});
   for(const file of pack.files){drop(file);for(const ask of file.waiting)ask.abort();}
  }
  files.clear();started.clear();
 }
 return Object.freeze({fetch:fetchFile,urgent,stop,dispose:stop,report:()=>({...stats})});
}
