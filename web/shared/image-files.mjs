// Keeps the picture files a page has downloaded (`image_keep_bytes` in player.presentation.json), so that a picture the
// game lets go of and asks for again is decoded from memory. Without it that is a second download wherever the browser
// keeps no cache, such as a sandboxed frame. While nothing the game asked for is on its way, the other pictures are
// fetched too: those after the furthest one used first, in `order`, then the rest. Files are small beside their pixels,
// and count against `maxBytes` only; decoded pictures stay under the image broker's budgets.
export const IMAGE_FILES_TASKS=6;
// Before the first frame the page thread is busy with the start and the line is idle, so more are asked for at once.
export const IMAGE_FILES_EARLY_TASKS=16;
// The file behind an object URL made here, for whoever decodes the picture again (image-staging.mjs).
const blobs=new Map();
export const imageFileBlob=url=>blobs.get(url)??null;
function makeUrl(blob){const url=URL.createObjectURL(blob);blobs.set(url,blob);return url;}
/** @param {{order?:string[],ids?:Iterable<string>,direct?:Iterable<string>,maxBytes:number,urlFor:(id:string)=>Promise<string>,fetchImpl?:Function,urgent?:Function,packed?:Function,fetchFile?:Function,createUrl?:Function,revokeUrl?:Function,tasks?:number}} options */
export function createImageFiles({order=[],ids=[],direct=[],maxBytes,urlFor,fetchImpl=globalThis.fetch,urgent,packed,fetchFile=(url,options)=>fetchBlob(url,options,fetchImpl),tasks=IMAGE_FILES_TASKS,
 createUrl=makeUrl,revokeUrl=url=>{setTimeout(()=>{blobs.delete(url);URL.revokeObjectURL(url);},30000);}}){
 // (An address may still be on its way to a decoder when its file is dropped, hence the late revoke.)
 const list=[...new Set([...order,...ids])],place=new Map(list.map((id,i)=>[id,i])),named=new Set(direct);
 const files=new Map(),coming=new Map(),failed=new Set(),used=new Set(),stopper=new AbortController();
 let bytes=0,started=false,early=false,full=false,furthest=-1,running=0,wanted=0;
 function keep(id,blob){
  // Oldest use first; a file bigger than the whole room is handed over and not kept.
  if(blob.size>maxBytes){const url=createUrl(blob);revokeUrl(url);return url;}
  for(const [old,file] of files){if(bytes+blob.size<=maxBytes)break;full=true;files.delete(old);bytes-=file.size;revokeUrl(file.url);}
  const file={url:createUrl(blob),size:blob.size};files.set(id,file);bytes+=file.size;return file.url;
 }
 function download(id,url,priority){
  if(!coming.has(id))coming.set(id,Promise.resolve().then(()=>url??urlFor(id)).then(at=>fetchFile(at,{priority,signal:stopper.signal})).then(blob=>keep(id,blob)).finally(()=>coming.delete(id)));
  return coming.get(id);
 }
 const missing=id=>!files.has(id)&&!coming.has(id)&&!failed.has(id);
 // A start picture was downloaded by the page itself, so a file of it to keep is the last thing worth fetching.
 const start=new Set(direct);
 function firstMissing(skip){for(let i=furthest+1;i<list.length;i++)if(missing(list[i])&&!skip?.has(list[i]))return list[i];for(let i=0;i<=furthest;i++)if(missing(list[i])&&!skip?.has(list[i]))return list[i];return null;}
 const nextId=()=>started?firstMissing(start)??firstMissing(null):order.find(id=>missing(id)&&!start.has(id))??null;
 // Ahead work never pushes out a file that was kept: it stops once the room is used up.
 function pump(){
  while((started||early)&&!full&&!wanted&&running<(started?tasks:IMAGE_FILES_EARLY_TASKS)&&bytes<maxBytes){
   const id=nextId();if(id===null)return;
   running++;download(id,null,'low').catch(()=>failed.add(id)).finally(()=>{running--;pump();});
  }
 }
 return Object.freeze({
  use(id){if(used.has(id))return;used.add(id);furthest=Math.max(furthest,place.get(id)??-1);},
  /** The address to decode `id` from: the kept file, or `url` itself when the file cannot be fetched. An abort ends
   * the wait at once, not the download: the file is kept for the next time. */
  async open(id,url,signal){
   const blob=packed?.(url);
   if(blob){const at=createUrl(blob);revokeUrl(at);return at;}
   const file=files.get(id);if(file){files.delete(id);files.set(id,file);return file.url;}
   // The page asked for these with <link rel="preload" as="image">, which only an image request picks up.
   if(named.delete(id)&&!coming.has(id))return url;
   if(coming.has(id))urgent?.(url);
   wanted++;
   let gone;const left=new Promise(done=>{gone=()=>done(url);signal?.addEventListener('abort',gone,{once:true});});
   try{return await Promise.race([download(id,url,'high').catch(()=>url),left]);}finally{signal?.removeEventListener('abort',gone);wanted--;pump();}
  },
  /** Downloads one now unless it is kept or on its way; rejects when it cannot be fetched. */
  async fetch(id){if(!files.has(id))await download(id,null,'low');},
  start(){started=true;pump();},
  /** While the game starts: only the pictures of `order`, which are the ones its first screens show. */
  startEarly(){early=true;pump();},
  stop(){started=early=false;stopper.abort();for(const file of files.values())revokeUrl(file.url);files.clear();bytes=0;},
  busy:()=>coming.size>0,
  /** Every picture asked for, in the order it was first asked for. */
  uses:()=>[...used],
  report:()=>({kept:files.size,bytes,max_bytes:maxBytes,coming:coming.size,failed:failed.size}),
 });
}
async function fetchBlob(url,{priority,signal},fetchImpl){
 const response=await fetchImpl(url,{priority,signal});if(!response.ok)throw Error(`IMAGE_FILE_FAILED: ${url} (${response.status})`);
 return response.blob();
}
