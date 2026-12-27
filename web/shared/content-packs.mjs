// Ordinary packs hand a file off once. A download hint keeps complete files as Blobs across releases.
const types={png:'image/png',jpg:'image/jpeg',jpeg:'image/jpeg',webp:'image/webp',ktx2:'image/ktx2',svg:'image/svg+xml',
 wav:'audio/wav',mp3:'audio/mpeg',ogg:'audio/ogg',flac:'audio/flac',json:'application/json'};
const cancelled=()=>new DOMException('Aborted','AbortError');
function response({type},bytes){
 if(bytes instanceof Blob)return new Response(bytes,{headers:{'Content-Type':type,'Content-Length':String(bytes.size)}});
 return new Response(new ReadableStream({start(c){c.enqueue(bytes);c.close();}}),{headers:{'Content-Type':type,'Content-Length':String(bytes.length)}});
}
export function createContentPacks({index,baseURI,fetchImpl=globalThis.fetch,early={},assets=[],maxBytes=32<<20,fetchKeepBytes=64<<20,busy=()=>false}={}){
 const files=new Map(),started=new Set(),stopper=new AbortController(),signals=new WeakMap();
 const bundles=new Map(),pending=new Set(),kept=new Set(),downloads=[];
 let retained=0,reading=0,wanted=0,quiet=0,timer;
 const stats={packs_loaded:0,files_from_packs:0,files_alone:0,bytes_unclaimed:0};
 const address=path=>new URL('content/'+path,baseURI).href;
 if(index&&index.version!==1)throw Error('CONTENT_PACK_INDEX_INVALID');
 for(const row of index?.packs??[]){
  if(!/^packs\/[a-z0-9_-]+\.bin$/i.test(row.path))throw Error('CONTENT_PACK_INDEX_INVALID');
  const pack={path:row.path,later:row.later,files:[],low:false,reader:null,background:row.background,keep:!!row.fetch,state:'idle'};
  if(row.fetch!==undefined&&(!Array.isArray(row.fetch)||row.fetch.some(name=>typeof name!=='string')))throw Error('CONTENT_PACK_INDEX_INVALID');
  for(const name of new Set([...(row.fetch??[]),...(row.bundle?[row.bundle]:[])])){
   if(!bundles.has(name))bundles.set(name,[]);
   bundles.get(name).push(pack);
  }
  if(pack.keep)downloads.push(pack);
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
  if(kept.delete(file))retained-=file.length;
  else if(file.kept)stats.bytes_unclaimed-=file.length;
  file.kept=null;file.spent=true;
 }
 function retain(file,bytes){
  const blob=new Blob([bytes],{type:file.type});
  file.kept=blob;kept.add(file);retained+=file.length;
  for(const old of kept){if(retained<=fetchKeepBytes)break;drop(old);}
  return blob;
 }
 function arrive(file,bytes){
  if(file.spent||file.kept)return;
  if(file.pack.keep)bytes=retain(file,bytes);
  else if(file.waiting.size)drop(file);
  else{
   file.kept=bytes;stats.bytes_unclaimed+=bytes.length;
   if(stats.bytes_unclaimed>maxBytes)for(const pack of started){
    for(const other of pack.files)if(other.kept&&!kept.has(other))drop(other);
    if(stats.bytes_unclaimed<=maxBytes)break;
   }
  }
  for(const ask of file.waiting){stats.files_from_packs++;ask.end(response(file,bytes));}
 }
 // One part at a time, and only on a line that has been quiet for a while: a scene asks for its files in several turns.
 function schedule(){
  if(timer!=null||!pending.size||stopper.signal.aborted)return;
  timer=setTimeout(()=>{
   timer=null;
   if(reading||wanted||busy()||globalThis.document?.hidden||globalThis.navigator?.onLine===false)quiet=-1;
   if(++quiet<3){schedule();return;}
   quiet=0;
   const pack=pending.values().next().value;
   if(pack)read(pack,'low');
  },100);
 }
 function fetchBundle(name){
  if(!fetchKeepBytes||stopper.signal.aborted)return;
  for(const pack of bundles.get(name)??[]){
   if(!pack.keep){
    pack.keep=true;downloads.push(pack);
    // A save can identify an ordinary bundle after a previous scene already spent it.
    if(pack.state==='ready'&&pack.files.some(file=>file.spent))pack.state='idle';
    if(pack.state!=='loading')for(const file of pack.files)file.spent=false;
    for(const file of pack.files)if(file.kept){
     stats.bytes_unclaimed-=file.length;retain(file,file.kept);
    }
   }
   if(pack.state==='idle'||pack.state==='failed'){pending.add(pack);pack.state='queued';}
  }
  schedule();
 }
 async function read(pack,priority){
  pending.delete(pack);reading++;pack.state='loading';
  started.add(pack);pack.low=priority==='low';
  const path='content/'+pack.path,first=early[path];delete early[path];
  try{
   const r=await (first??fetchImpl(new URL(path,baseURI),{priority,signal:stopper.signal}));
   if(r.status!==200||stopper.signal.aborted){r.body?.cancel().catch(()=>{});throw Error('CONTENT_PACK_FAILED');}
   const reader=pack.reader=r.body.getReader();
   let chunk=null,pos=0;
   for(const file of pack.files){
    const bytes=file.spent||file.kept?null:new Uint8Array(file.length);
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
   stats.packs_loaded++;pack.state='ready';
  }catch{
   pack.state='failed';
   for(const file of pack.files)if(!file.kept&&!file.spent){
    if(!pack.keep)drop(file);
    for(const ask of file.waiting)ask.fallback();
   }
  }finally{
   pack.reader?.cancel().catch(()=>{});pack.reader=null;reading--;schedule();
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
   const bytes=file.kept;if(!kept.has(file))drop(file);stats.files_from_packs++;return response(file,bytes);
  }
  if(pack.state==='failed'||pack.background&&pack.state!=='loading')return alone(url,options);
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
      if(!pack.keep)drop(file);
      for(const waiter of file.waiting)waiter.end(response(file,bytes));
     },()=>{});
    },pack.background?500:3000); // A background part carries far more than this one file.
   }
   const ask={end,abort,hurry,fallback};
   file.waiting.add(ask);signal?.addEventListener('abort',abort,{once:true});
   // The bundle of a scene that was going to come later comes now: whoever opens the scene needs all of it.
   if(pack.state==='queued'||!started.has(pack))read(pack,priority);
   if(pack.low&&priority!=='low')hurry();
  });
 }
 function stop(){
  stopper.abort();clearTimeout(timer);pending.clear();
  for(const pack of started){
   pack.reader?.cancel().catch(()=>{});
   for(const file of pack.files){drop(file);for(const ask of file.waiting)ask.abort();}
  }
  files.clear();started.clear();
 }
 function report(){
  if(!downloads.length)return {...stats};
  const parts=downloads.map(pack=>{
   const here=pack.files.filter(file=>kept.has(file));
   return {path:pack.path,state:pack.state==='ready'&&here.length<pack.files.length?'evicted':pack.state,
    files:here.length,bytes:here.reduce((n,file)=>n+file.length,0),total_files:pack.files.length,total_bytes:pack.files.reduce((n,file)=>n+file.length,0)};
  });
  return {...stats,fetch:{files:kept.size,bytes:retained,max_bytes:fetchKeepBytes,parts}};
 }
 async function fetch(url,options){
  wanted++;
  try{return await fetchFile(url,options);}finally{wanted--;}
 }
 // The image decoder can borrow the Blob directly, without a second picture-cache entry.
 function picture(url){
  const file=files.get(new URL(url,baseURI).href);
  if(!kept.has(file))return null;
  stats.files_from_packs++;return file.kept;
 }
 return Object.freeze({fetch,fetchBundle,picture,urgent,stop,dispose:stop,report});
}
